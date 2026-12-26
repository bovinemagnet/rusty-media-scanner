//! Asks the real services, a few times each, to see that they still answer as this crate expects. It
//! never runs by itself:
//!
//! `cargo test -p scanner-integrations --test live -- --ignored --nocapture`
//!
//! MusicBrainz refuses many requests at busy times, whoever asks. If it says that it is busy, try later.
//! The barcodes are of things that many shops sold. Only what is unlikely to change is checked; the
//! answers are printed, to be read.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use scanner_domain::catalogue::MediaType;
use scanner_domain::lookup::{Answer, Source, Trouble};
use scanner_integrations::{Services, kept, net, service::Clock};

static RUNNING: AtomicBool = AtomicBool::new(false);

/// The services, as the app asks them.
fn services() -> Services {
    let ask = net::ask(concat!("RustyMediaScanner/", env!("CARGO_PKG_VERSION")));
    let ask = Arc::new(move |address: &str| {
        let reply = ask(address);
        match &reply {
            Ok(reply) => {
                let start: String = reply.body.chars().take(1500).collect();
                let (status, wait) = (reply.status, &reply.retry_after);
                println!("\n{address}\n  {status}, Retry-After {wait:?}\n  {start}");
            }
            Err(trouble) => println!("\n{address}\n  {trouble:?}"),
        }
        reply
    });
    Services::new(ask, Clock::default())
}

fn by_barcode(services: &Services, source: Source, code: &str) -> Answer {
    let (answer, keep) = services.by_barcode(source, code, &RUNNING).unwrap();
    println!("\n{code}: {answer:#?}");
    if let (Answer::One(found), Some(json)) = (&answer, keep) {
        let read = kept(source, &json).expect("what is kept can be read");
        assert_eq!(read.title, found.title);
    }
    answer
}

/// The archive has some covers under plain addresses. The app asks for those over HTTPS too.
fn has_a_cover(answer: &Answer) {
    if let Answer::One(found) = answer {
        let cover = found.cover_url.as_deref().expect("it has a cover");
        assert!(cover.starts_with("http"), "{cover}");
    }
}

#[test]
#[ignore = "asks musicbrainz.org and coverartarchive.org"]
fn musicbrainz_knows_an_album() {
    let services = services();
    // The same UPC-A as it is printed, and as an EAN-13.
    for code in ["724385522925", "0724385522925"] {
        let answer = by_barcode(&services, Source::MusicBrainz, code);
        assert_ne!(answer, Answer::Nothing, "{code}");
        has_a_cover(&answer);
        if let Answer::Several(offered) = &answer {
            let one = services.release(&offered[0].source_id, &RUNNING).unwrap();
            println!("\nchosen: {one:#?}");
            assert!(matches!(&one, Answer::One(found) if found.media_type == MediaType::Music));
            has_a_cover(&one);
        }
    }
    let title = services.by_title(Source::MusicBrainz, "Kind of Blue", &RUNNING);
    println!("\nby title: {title:#?}");
    assert!(matches!(title, Ok(Answer::Several(_))));
}

#[test]
#[ignore = "asks openlibrary.org"]
fn open_library_knows_a_book() {
    let services = services();
    for code in ["9780141036144", "0141036141"] {
        let answer = by_barcode(&services, Source::OpenLibrary, code);
        assert!(matches!(answer, Answer::One(_)), "{code}");
        has_a_cover(&answer);
    }
    let unknown = by_barcode(&services, Source::OpenLibrary, "9780149998734");
    assert_eq!(unknown, Answer::Nothing);
    let title = services.by_title(Source::OpenLibrary, "The Left Hand of Darkness", &RUNNING);
    println!("\nby title: {title:#?}");
    assert!(matches!(title, Ok(Answer::One(_) | Answer::Several(_))));
}

#[test]
#[ignore = "asks upcitemdb.com, which allows 100 requests a day"]
fn upcitemdb_answers_without_a_key() {
    let services = services();
    // A film, and an album that shops know too.
    for code in ["085391773726", "724385522925"] {
        match services.by_barcode(Source::Upcitemdb, code, &RUNNING) {
            Ok((answer, _)) => {
                println!("\n{code}: {answer:#?}");
                has_a_cover(&answer);
            }
            Err(Trouble::Busy { again_in }) => println!("\nbusy for {again_in:?}"),
            Err(trouble) => panic!("{trouble:?}"),
        }
    }
}
