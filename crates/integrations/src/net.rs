//! HTTPS for everything in the app that uses the network: public addresses only, at each redirect.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use scanner_domain::lookup::Trouble;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::unversioned::{
    resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
    transport::{DefaultConnector, NextTimeout},
};

use crate::service::{Ask, Reply};

/// How long a service has to send its whole answer.
const TIMEOUT: Duration = Duration::from_secs(20);
/// The largest answer that is read.
const MOST_BYTES: u64 = 4 * 1024 * 1024;

/// Asks as `user_agent`, and says nothing else of the app. The connection is set up when it is first
/// needed.
pub fn ask(user_agent: &'static str) -> Ask {
    let shared = OnceLock::new();
    Arc::new(move |address| {
        let agent = shared.get_or_init(|| agent(true, Public::default()));
        get(agent, user_agent, address)
    })
}

fn get(agent: &ureq::Agent, user_agent: &str, address: &str) -> Result<Reply, Trouble> {
    let ask = || {
        let mut answer = agent
            .get(address)
            .config()
            // As an error it would come without its headers.
            .http_status_as_error(false)
            .build()
            .header("User-Agent", user_agent)
            .call()?;
        let retry_after = answer.headers().get("Retry-After");
        let retry_after = retry_after.and_then(|value| Some(value.to_str().ok()?.to_owned()));
        let body = answer
            .body_mut()
            .with_config()
            .limit(MOST_BYTES)
            .read_to_vec()?;
        Ok((answer.status().as_u16(), retry_after, body))
    };
    let (status, retry_after, body) = ask().map_err(|e: ureq::Error| match e {
        ureq::Error::BodyExceedsLimit(_)
        | ureq::Error::RequireHttpsOnly(_)
        | ureq::Error::TooManyRedirects => Trouble::Unreadable,
        _ => Trouble::Unreachable,
    })?;
    let body = String::from_utf8(body).map_err(|_| Trouble::Unreadable)?;
    Ok(Reply {
        status,
        retry_after,
        body,
    })
}
/// Resolves names as `ureq` does, but only to public addresses. An address in an imported file could
/// name a computer on the user's own network, or lead to one, and none of the services is there.
#[derive(Debug, Default)]
pub struct Public(DefaultResolver);

impl Resolver for Public {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let found = self.0.resolve(uri, config, timeout)?;
        // The user's own proxy is asked for by name here too, and may well be on their network.
        let proxy = config.proxy().map(|proxy| proxy.uri());
        if proxy.is_some_and(|proxy| proxy.authority() == uri.authority()) {
            return Ok(found);
        }
        let mut public = self.empty();
        for address in found.iter().filter(|address| is_public(address.ip())) {
            public.push(*address);
        }
        if public.is_empty() {
            return Err(ureq::Error::HostNotFound);
        }
        Ok(public)
    }
}

fn is_public(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(address) => {
            !(address.is_loopback()
                || address.is_private()
                || address.is_link_local()
                || match address.octets() {
                    // "This network", protocol assignments, multicast and reserved.
                    [0 | 224.., ..] | [192, 0, 0, _] => true,
                    // Shared by a provider's customers, and by private networks such as Tailscale's.
                    [100, second, ..] => second & 0xc0 == 64,
                    _ => false,
                })
        }
        IpAddr::V6(address) => match address.segments() {
            // NAT64: the last part is the IPv4 address it leads to.
            [0x64, 0xff9b, 0, 0, 0, 0, high, low] => is_public(IpAddr::V4(Ipv4Addr::from(
                (u32::from(high) << 16) | u32::from(low),
            ))),
            // Teredo and 6to4 lead to an IPv4 address too, and nobody's cover service uses them.
            [0x2001, 0, ..] | [0x2002, ..] => false,
            [first, ..] => first & 0xe000 == 0x2000,
        },
    }
}

/// Asks over HTTPS, at each redirect too, unless a test says otherwise. A request says nothing of the
/// app or of who is asking, unless it adds that.
pub fn agent(https_only: bool, resolver: impl Resolver) -> ureq::Agent {
    agent_within(TIMEOUT, https_only, resolver)
}

fn agent_within(timeout: Duration, https_only: bool, resolver: impl Resolver) -> ureq::Agent {
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(Arc::new(provider))
        .build();
    let config = ureq::Agent::config_builder()
        .https_only(https_only)
        .tls_config(tls)
        .max_redirects(5)
        .timeout_global(Some(timeout))
        .build();
    ureq::Agent::with_parts(config, DefaultConnector::default(), resolver)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    fn asked(port: u16) -> Result<Reply, Trouble> {
        get(
            &agent(false, DefaultResolver::default()),
            "Test/1",
            &format!("http://127.0.0.1:{port}/a?query=1"),
        )
    }

    #[test]
    fn only_public_addresses_are_contacted() {
        for (address, public) in [
            ("104.16.61.155", true),
            ("207.241.224.2", true),
            ("127.0.0.1", false),
            ("0.0.0.0", false),
            ("10.0.0.5", false),
            ("172.16.3.4", false),
            ("192.168.1.1", false),
            ("169.254.169.254", false),
            ("100.64.1.1", false),
            ("224.0.0.1", false),
            ("255.255.255.255", false),
            ("2606:4700::6810:3d9b", true),
            ("::1", false),
            ("::", false),
            ("fe80::1", false),
            ("fd00::1", false),
            ("ff02::1", false),
            ("192.0.0.8", false),
            ("240.0.0.1", false),
            // Some VPN tools answer for every name with one of these.
            ("198.18.0.7", true),
            // IPv4 addresses inside others: 6to4 and Teredo.
            ("2002:c0a8:101::1", false),
            ("2001:0:4136:e378::1", false),
            ("2001:4860:4860::8888", true),
            ("::ffff:192.168.1.1", false),
            ("::ffff:104.16.61.155", true),
            // A network that reaches IPv4 through IPv6 (NAT64).
            ("64:ff9b::6810:3d9b", true),
            ("64:ff9b::c0a8:101", false),
        ] {
            assert_eq!(is_public(address.parse().unwrap()), public, "{address}");
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        for host in ["127.0.0.1", "localhost"] {
            let got = get(
                &agent(false, Public::default()),
                "Test/1",
                &format!("http://{host}:{port}/"),
            );
            assert_eq!(got, Err(Trouble::Unreachable), "{host}");
        }
        assert!(listener.accept().is_err(), "nothing connected");
    }

    #[test]
    fn the_users_own_proxy_may_be_on_their_network() {
        // It refuses, which is enough to see that it was asked.
        let (port, serving) = server(vec![answer("403 Forbidden", "", b"")]);
        let proxy = ureq::Proxy::new(&format!("http://127.0.0.1:{port}")).unwrap();
        let config = ureq::Agent::config_builder().proxy(Some(proxy)).build();
        let agent = ureq::Agent::with_parts(config, DefaultConnector::default(), Public::default());
        assert!(get(&agent, "Test/1", "https://covers.example/a.jpg").is_err());
        let asked = serving.join().unwrap().remove(0);
        assert!(asked.starts_with("CONNECT covers.example"), "{asked}");
    }

    /// Answers each connection with the next of `answers`, and says how many it had.
    fn server(answers: Vec<Vec<u8>>) -> (u16, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let serving = std::thread::spawn(move || {
            answers
                .into_iter()
                .map(|answer| {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut request = Vec::new();
                    // It can come in pieces; an empty line ends it.
                    while !request.ends_with(b"\r\n\r\n") {
                        let mut piece = [0; 4096];
                        let read = stream.read(&mut piece).unwrap();
                        assert_ne!(read, 0, "the request was cut short");
                        request.extend(&piece[..read]);
                    }
                    let _ = stream.write_all(&answer);
                    String::from_utf8_lossy(&request).into_owned()
                })
                .collect()
        });
        (port, serving)
    }

    fn answer(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
        let mut answer = format!(
            "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n",
            body.len()
        )
        .into_bytes();
        answer.extend(body);
        answer
    }

    #[test]
    fn a_reply_is_passed_on_whatever_its_status() {
        for (status, headers, body, retry_after) in [
            ("200 OK", "", "{\"a\":\"é\"}", None),
            ("404 Not Found", "", "none", None),
            (
                "503 Service Unavailable",
                "Retry-After: 30\r\n",
                "",
                Some("30"),
            ),
        ] {
            let (port, serving) = server(vec![answer(status, headers, body.as_bytes())]);
            let expected = Reply {
                status: status[..3].parse().unwrap(),
                retry_after: retry_after.map(Into::into),
                body: body.into(),
            };
            assert_eq!(asked(port), Ok(expected));
            let request = serving.join().unwrap().remove(0);
            let mut lines: Vec<_> = request.trim_end().lines().map(str::to_lowercase).collect();
            assert_eq!(lines.remove(0), "get /a?query=1 http/1.1");
            lines.sort();
            // Nothing else about the computer or the user.
            assert_eq!(
                lines,
                [
                    "accept: */*".to_string(),
                    format!("host: 127.0.0.1:{port}"),
                    "user-agent: test/1".into()
                ]
            );
        }
    }

    #[test]
    fn what_cannot_be_read_is_not_the_same_as_no_network() {
        let too_large = vec![b' '; MOST_BYTES as usize + 1];
        for (reply, expected) in [
            (answer("200 OK", "", &too_large), Trouble::Unreadable),
            (answer("200 OK", "", b"\xff\xfe"), Trouble::Unreadable),
            (
                b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nshort".to_vec(),
                Trouble::Unreachable,
            ),
            (Vec::new(), Trouble::Unreachable),
        ] {
            let (port, serving) = server(vec![reply]);
            assert_eq!(asked(port), Err(expected));
            serving.join().unwrap();
        }
        // Nobody listens there any more.
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        assert_eq!(asked(port), Err(Trouble::Unreachable));
    }

    #[test]
    fn a_service_that_does_not_answer_is_given_up() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let hurried = agent_within(Duration::from_millis(50), false, DefaultResolver::default());
        let got = get(&hurried, "Test/1", &format!("http://127.0.0.1:{port}/"));
        assert_eq!(got, Err(Trouble::Unreachable));
    }
}
