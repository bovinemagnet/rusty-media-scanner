//! One service: how often it may be asked, and when it has asked to be left alone.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use jiff::{Timestamp, fmt::rfc2822};
use scanner_domain::lookup::Trouble;
use serde::de::DeserializeOwned;

/// Asks what is at an address. It blocks, so it runs in the background.
pub type Ask = Arc<dyn Fn(&str) -> Result<Reply, Trouble> + Send + Sync>;

/// What a service sent back, whether or not it was what was wanted.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub status: u16,
    /// The `Retry-After` header.
    pub retry_after: Option<String>,
    pub body: String,
}

/// The time, and waiting for it.
#[derive(Clone)]
pub struct Clock {
    pub now: Arc<dyn Fn() -> Instant + Send + Sync>,
    pub wait: Arc<dyn Fn(Duration) + Send + Sync>,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            now: Arc::new(Instant::now),
            wait: Arc::new(std::thread::sleep),
        }
    }
}

/// How long a busy service is left alone if it doesn't say: MyMediaScanner's time.
const REST: Duration = Duration::from_secs(10);
/// The longest that one is left alone, whatever it says.
const LONGEST_REST: Duration = Duration::from_secs(15 * 60);
/// A rest that is waited for. After a longer one it is up to the user to ask again.
const SHORT_REST: Duration = Duration::from_secs(5);
/// How often an overloaded service that asks for a short rest is asked again. MusicBrainz refuses many
/// requests in this way at busy times, whoever asks, and answers the next.
const TRIES_AGAIN: usize = 3;
/// How often one that waits for its turn looks whether anybody still wants the answer.
const LOOK: Duration = Duration::from_millis(100);

pub struct Service {
    ask: Ask,
    /// The least time from one request to the next.
    every: Duration,
    /// How long it is left alone if it is busy and doesn't say.
    pub rest: Duration,
    /// The longest that it is left alone, whatever it says.
    pub longest_rest: Duration,
    /// What a refusal says once it has been asked as often as it allows, if it has a limit for that: it
    /// is then left alone for the longest time.
    pub used_up: Option<&'static str>,
    /// The statuses that say that it doesn't know what it was asked for.
    pub nothing: &'static [u16],
    clock: Clock,
    turns: Mutex<Turns>,
}

#[derive(Default)]
struct Turns {
    next: Option<Instant>,
    resting_until: Option<Instant>,
}

impl Service {
    pub fn new(ask: Ask, every: Duration, clock: Clock) -> Self {
        Self {
            ask,
            every,
            rest: REST,
            longest_rest: LONGEST_REST,
            used_up: None,
            nothing: &[404],
            clock,
            turns: Mutex::default(),
        }
    }

    /// What is at the address, or `None` if there is nothing. It waits for its turn, and through short
    /// rests, and gives up once `stop` is set.
    pub fn get<T: DeserializeOwned>(
        &self,
        address: &str,
        stop: &AtomicBool,
    ) -> Result<Option<T>, Trouble> {
        let mut tries_again = TRIES_AGAIN;
        loop {
            self.take_turn(stop)?;
            let reply = (self.ask)(address)?;
            return match reply.status {
                200..=299 => serde_json::from_str(&reply.body)
                    .map(Some)
                    .map_err(|_| Trouble::Unreadable),
                status if self.nothing.contains(&status) => Ok(None),
                401 | 403 => Err(Trouble::Refused),
                429 | 503 => {
                    let again_in = rest(reply.retry_after.as_deref(), Timestamp::now())
                        .unwrap_or_else(|| match self.used_up {
                            Some(used_up) if reply.body.contains(used_up) => self.longest_rest,
                            _ => self.rest,
                        })
                        .clamp(Duration::from_secs(1), self.longest_rest);
                    self.turns().resting_until = Some((self.clock.now)() + again_in);
                    if reply.status == 503 && tries_again > 0 {
                        // Only a short rest is waited for.
                        tries_again -= 1;
                        continue;
                    }
                    Err(Trouble::Busy { again_in })
                }
                408 | 500.. => Err(Trouble::Unreachable),
                _ => Err(Trouble::Unreadable),
            };
        }
    }

    fn turns(&self) -> std::sync::MutexGuard<'_, Turns> {
        self.turns.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn take_turn(&self, stop: &AtomicBool) -> Result<(), Trouble> {
        loop {
            if stop.load(Ordering::SeqCst) {
                // Nobody reads this answer.
                return Err(Trouble::Unreachable);
            }
            let left = {
                let mut turns = self.turns();
                let now = (self.clock.now)();
                let left = |until: Option<Instant>| {
                    until.map_or(Duration::ZERO, |until| until.saturating_duration_since(now))
                };
                let again_in = left(turns.resting_until);
                if again_in > SHORT_REST {
                    return Err(Trouble::Busy { again_in });
                }
                let left = again_in.max(left(turns.next));
                if left.is_zero() {
                    turns.next = Some(now + self.every);
                    return Ok(());
                }
                left
            };
            (self.clock.wait)(left.min(LOOK));
        }
    }
}

/// How long a service asks to be left alone: a number of seconds, or a date.
fn rest(header: Option<&str>, now: Timestamp) -> Option<Duration> {
    let header = header?.trim();
    header.parse().map(Duration::from_secs).ok().or_else(|| {
        let until = rfc2822::parse(header).ok()?.timestamp();
        Some(Duration::try_from(until.duration_since(now)).unwrap_or_default())
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    /// A clock that only moves when something waits on it.
    pub fn clock() -> (Clock, Arc<Mutex<Duration>>) {
        let start = Instant::now();
        let passed = Arc::new(Mutex::new(Duration::ZERO));
        let (read, wait) = (passed.clone(), passed.clone());
        let clock = Clock {
            now: Arc::new(move || start + *read.lock().unwrap()),
            wait: Arc::new(move |time| *wait.lock().unwrap() += time),
        };
        (clock, passed)
    }

    pub fn reply(status: u16, body: &str) -> Reply {
        Reply {
            status,
            retry_after: None,
            body: body.into(),
        }
    }

    static RUNNING: AtomicBool = AtomicBool::new(false);

    #[test]
    fn requests_are_spaced_and_the_first_does_not_wait() {
        let (clock, passed) = clock();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let times = (asked.clone(), passed.clone());
        let ask: Ask = Arc::new(move |_| {
            times.0.lock().unwrap().push(*times.1.lock().unwrap());
            Ok(reply(200, "1"))
        });
        let service = Service::new(ask, Duration::from_millis(1100), clock);
        for _ in 0..3 {
            assert_eq!(
                service.get::<i64>("https://a.example/", &RUNNING),
                Ok(Some(1))
            );
        }
        *passed.lock().unwrap() += Duration::from_secs(5);
        service.get::<i64>("https://a.example/", &RUNNING).unwrap();
        let asked: Vec<_> = asked
            .lock()
            .unwrap()
            .iter()
            .map(Duration::as_millis)
            .collect();
        assert_eq!(asked, [0, 1100, 2200, 7200]);
    }

    #[test]
    fn answers_say_what_went_wrong() {
        let busy = |seconds| {
            Err(Trouble::Busy {
                again_in: Duration::from_secs(seconds),
            })
        };
        for (answer, expected) in [
            (Ok(reply(200, "7")), Ok(Some(7))),
            (Ok(reply(404, "<html>")), Ok(None)),
            (Ok(reply(200, "<html>")), Err(Trouble::Unreadable)),
            (Ok(reply(200, "")), Err(Trouble::Unreadable)),
            (Ok(reply(400, "")), Err(Trouble::Unreadable)),
            (Ok(reply(401, "")), Err(Trouble::Refused)),
            (Ok(reply(403, "")), Err(Trouble::Refused)),
            (Ok(reply(408, "")), Err(Trouble::Unreachable)),
            (Ok(reply(500, "")), Err(Trouble::Unreachable)),
            (Ok(reply(502, "")), Err(Trouble::Unreachable)),
            (Ok(reply(429, "")), busy(10)),
            (Ok(reply(503, "")), busy(10)),
            (Err(Trouble::Unreachable), Err(Trouble::Unreachable)),
        ] {
            let given = answer.clone();
            let service = Service::new(Arc::new(move |_| given.clone()), Duration::ZERO, clock().0);
            assert_eq!(
                service.get::<i64>("https://a.example/", &RUNNING),
                expected,
                "{answer:?}"
            );
        }
    }

    #[test]
    fn a_busy_service_is_left_alone_for_as_long_as_it_says() {
        let (clock, passed) = clock();
        let count = Arc::new(AtomicUsize::new(0));
        let counting = count.clone();
        let ask: Ask = Arc::new(move |_| {
            Ok(match counting.fetch_add(1, Ordering::SeqCst) {
                0 => Reply {
                    retry_after: Some("30".into()),
                    ..reply(503, "")
                },
                _ => reply(200, "1"),
            })
        });
        let service = Service::new(ask, Duration::ZERO, clock);
        let get = || service.get::<i64>("https://a.example/", &RUNNING);
        let busy = |seconds| {
            Err(Trouble::Busy {
                again_in: Duration::from_secs(seconds),
            })
        };
        assert_eq!(get(), busy(30));
        *passed.lock().unwrap() += Duration::from_secs(24);
        assert_eq!(get(), busy(6));
        assert_eq!(count.load(Ordering::SeqCst), 1, "it wasn't asked");
        // So little is waited for.
        *passed.lock().unwrap() += Duration::from_secs(1);
        assert_eq!(get(), Ok(Some(1)));
        assert_eq!(passed.lock().unwrap().as_secs(), 30);
    }

    #[test]
    fn an_overloaded_service_is_asked_again_when_it_says_so() {
        let running = || Arc::new(AtomicBool::new(false));
        // The status, what it says, how often it does, how often it is asked, and what comes of it.
        for (status, says, times, asked, seconds, expected) in [
            (503, Some("1"), 1, 2, 1, Ok(Some(1))),
            (503, Some("1"), 3, 4, 3, Ok(Some(1))),
            (503, Some("5"), 1, 2, 5, Ok(Some(1))),
            (503, Some("1"), 9, 4, 3, Err(1)),
            (503, Some("6"), 9, 1, 0, Err(6)),
            (503, None, 9, 1, 0, Err(10)),
            // It was asked too often. That isn't put right by asking again.
            (429, Some("1"), 9, 1, 0, Err(1)),
        ] {
            let (clock, passed) = clock();
            let count = Arc::new(AtomicUsize::new(0));
            let counting = count.clone();
            let ask: Ask = Arc::new(move |_| {
                Ok(match counting.fetch_add(1, Ordering::SeqCst) {
                    n if n < times => Reply {
                        retry_after: says.map(String::from),
                        ..reply(status, "")
                    },
                    _ => reply(200, "1"),
                })
            });
            let service = Service::new(ask, Duration::ZERO, clock);
            let expected = expected.map_err(|seconds| Trouble::Busy {
                again_in: Duration::from_secs(seconds),
            });
            let case = format!("{status} {says:?}, {times} times");
            let got = service.get::<i64>("https://a.example/", &running());
            assert_eq!(got, expected, "{case}");
            assert_eq!(count.load(Ordering::SeqCst), asked, "{case}");
            assert_eq!(passed.lock().unwrap().as_secs(), seconds, "{case}");
        }
    }

    #[test]
    fn an_overloaded_service_is_not_asked_again_for_nobody() {
        let (mut clock, _) = clock();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        clock.wait = Arc::new(move |_| stopping.store(true, Ordering::SeqCst));
        let count = Arc::new(AtomicUsize::new(0));
        let counting = count.clone();
        let ask: Ask = Arc::new(move |_| {
            counting.fetch_add(1, Ordering::SeqCst);
            Ok(Reply {
                retry_after: Some("1".into()),
                ..reply(503, "")
            })
        });
        let service = Service::new(ask, Duration::ZERO, clock);
        let got = service.get::<i64>("https://a.example/", &stop);
        assert_eq!(got, Err(Trouble::Unreachable));
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_service_can_have_its_own_rest_and_its_own_nothing() {
        let (clock, _) = clock();
        for (status, asked, expected) in [
            (429, None, 60),
            (429, Some("7200"), 7200),
            (429, Some("99999999"), 86400),
        ] {
            let ask: Ask = Arc::new(move |_| {
                Ok(Reply {
                    retry_after: asked.map(String::from),
                    ..reply(status, "")
                })
            });
            let mut service = Service::new(ask, Duration::ZERO, clock.clone());
            service.rest = Duration::from_secs(60);
            service.longest_rest = Duration::from_secs(86400);
            let again_in = Duration::from_secs(expected);
            assert_eq!(
                service.get::<i64>("https://a.example/", &RUNNING),
                Err(Trouble::Busy { again_in }),
                "{asked:?}"
            );
        }
        let mut service = Service::new(Arc::new(|_| Ok(reply(400, ""))), Duration::ZERO, clock);
        service.nothing = &[400, 404];
        assert_eq!(service.get::<i64>("https://a.example/", &RUNNING), Ok(None));
    }

    #[test]
    fn a_wait_is_seconds_or_a_date_and_never_absurd() {
        let now = "2026-12-26T07:28:00Z".parse().unwrap();
        for (header, seconds) in [
            (None, None),
            (Some("120"), Some(120)),
            (Some(" 5 "), Some(5)),
            (Some("Sat, 26 Dec 2026 07:29:30 GMT"), Some(90)),
            (Some("Sat, 26 Dec 2026 07:27:00 GMT"), Some(0)),
            (Some("-4"), None),
            (Some("soon"), None),
            (Some("99999999999999999999999"), None),
        ] {
            assert_eq!(
                rest(header, now),
                seconds.map(Duration::from_secs),
                "{header:?}"
            );
        }
        for (asked, seconds) in [("0", 1), ("99999999", 900)] {
            let ask: Ask = Arc::new(move |_| {
                Ok(Reply {
                    retry_after: Some(asked.into()),
                    ..reply(429, "")
                })
            });
            let service = Service::new(ask, Duration::ZERO, clock().0);
            let again_in = Duration::from_secs(seconds);
            assert_eq!(
                service.get::<i64>("https://a.example/", &RUNNING),
                Err(Trouble::Busy { again_in })
            );
        }
    }

    #[test]
    fn one_that_nobody_waits_for_any_more_is_not_asked() {
        let (mut clock, _) = clock();
        let stop = Arc::new(AtomicBool::new(false));
        let (stopping, wait) = (stop.clone(), clock.wait.clone());
        clock.wait = Arc::new(move |time| {
            stopping.store(true, Ordering::SeqCst);
            wait(time);
        });
        let count = Arc::new(AtomicUsize::new(0));
        let counting = count.clone();
        let ask: Ask = Arc::new(move |_| {
            counting.fetch_add(1, Ordering::SeqCst);
            Ok(reply(200, "1"))
        });
        let service = Service::new(ask, Duration::from_secs(1), clock);
        service.get::<i64>("https://a.example/", &stop).unwrap();
        // It is given up while it waits for its turn.
        assert!(service.get::<i64>("https://a.example/", &stop).is_err());
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }
}
