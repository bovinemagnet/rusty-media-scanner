//! What shops call the things that they sell, from UPCitemdb, read as MyMediaScanner reads it
//! (`UpcitemdbApi`, `UpcMapper`).

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use scanner_domain::barcode;
use scanner_domain::catalogue::MediaType;
use scanner_domain::lookup::{Answer, Found, Source, Trouble};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::service::{Ask, Clock, Service};

/// The plan that needs no key: 100 requests a day for each internet address, and 6 a minute.
const LOOKUP: &str = "https://api.upcitemdb.com/prod/trial/lookup";
const EVERY: Duration = Duration::from_secs(10);
/// Asking while it refuses makes it refuse for longer.
const REST: Duration = Duration::from_secs(15 * 60);
/// The longest that it is until the next day's requests. It may say how long that is.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

pub struct Upcitemdb {
    shops: Service,
}

impl Upcitemdb {
    pub fn new(ask: Ask, clock: Clock) -> Self {
        let mut shops = Service::new(ask, EVERY, clock);
        shops.rest = REST;
        shops.longest_rest = DAY;
        shops.used_up = Some("EXCEED_LIMIT");
        // 400 is for a number that can't be a barcode.
        shops.nothing = &[400, 404];
        Self { shops }
    }

    /// What is sold with this barcode, and what to keep for the next time (see [`kept`]). It blocks,
    /// for up to ten seconds if it has to wait for its turn.
    pub fn by_barcode(
        &self,
        code: &str,
        stop: &AtomicBool,
    ) -> Result<(Answer, Option<String>), Trouble> {
        let address = Url::parse_with_params(LOOKUP, [("upc", code)]).expect("it is the one above");
        let answer: Option<Items> = self.shops.get(address.as_str(), stop)?;
        let mut items = answer.and_then(|answer| answer.items).unwrap_or_default();
        items.retain(|item| item.title.as_ref().is_some_and(|title| !title.is_empty()));
        let is_it = |item: &Item| {
            let ean = item.ean.as_deref();
            ean.is_some_and(|ean| barcode::is_same(ean, code))
        };
        // MyMediaScanner looks for the very same digits, which a UPC-A never has here.
        let item = items.iter().find(|item| is_it(item)).or(items.first());
        Ok(match item {
            None => (Answer::Nothing, None),
            Some(item) => (
                Answer::One(Box::new(item.found())),
                serde_json::to_string(item).ok(),
            ),
        })
    }
}

/// What [`Upcitemdb::by_barcode`] or MyMediaScanner kept, or `None` if it can't be read.
pub fn kept(json: &str) -> Option<Found> {
    let item: Item = serde_json::from_str(json).ok()?;
    Some(item.found())
}

#[derive(Deserialize)]
struct Items {
    items: Option<Vec<Item>>,
}

/// The fields that MyMediaScanner keeps, in its order: a kept answer is this, written out.
#[derive(Deserialize, Serialize)]
struct Item {
    ean: Option<String>,
    title: Option<String>,
    description: Option<String>,
    brand: Option<String>,
    category: Option<String>,
    images: Option<Vec<String>>,
}

impl Item {
    fn found(&self) -> Found {
        // The pictures are on the shops' own sites. One that isn't at an HTTPS address is never fetched.
        let mut images = self.images.iter().flatten();
        Found {
            sources: vec![Source::Upcitemdb.name().into()],
            media_type: media_type(self.category.as_deref().unwrap_or_default()),
            title: self.title.clone(),
            subtitle: None,
            description: self.description.clone(),
            year: None,
            publisher: self.brand.clone(),
            format: None,
            genres: Vec::new(),
            cover_url: images.find(|image| image.starts_with("https://")).cloned(),
            series_id: None,
            series_name: None,
            critic_score: None,
            critic_source: None,
            extra_metadata: "{}".into(),
        }
    }
}

/// MyMediaScanner's `_guessMediaType`. The category is a path of Google's, such as
/// `Media > DVDs & Videos`.
fn media_type(category: &str) -> MediaType {
    let category = category.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| category.contains(word));
    if has(&["book"]) {
        MediaType::Book
    } else if has(&["music", "cd", "vinyl"]) {
        MediaType::Music
    } else if has(&["game"]) {
        MediaType::Game
    } else if has(&["movie", "dvd", "blu-ray", "video"]) {
        MediaType::Film
    } else {
        MediaType::Unknown
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::*;
    use crate::service::Reply;
    use crate::service::tests::{clock, reply};

    static RUNNING: AtomicBool = AtomicBool::new(false);

    const DISC: &str = r#"{"code":"OK","total":2,"offset":0,"items":[
        {"ean":"5555555555550","title":"Another Thing","category":"Toys"},
        {"ean":"0012345678905","upc":"012345678905","title":"Made-up Film (DVD, 1999)",
         "description":"A film.","brand":"A Studio","model":"","category":"Media > DVDs & Videos",
         "lowest_recorded_price":1.5,"images":["http://shop.example/1.jpg","https://shop.example/2.jpg"],
         "offers":[{"merchant":"A Shop","price":9.99}]}]}"#;

    type Asked = Arc<Mutex<Vec<String>>>;

    fn answering(status: u16, body: &'static str) -> (Upcitemdb, Asked, Arc<Mutex<Duration>>) {
        let asked = Asked::default();
        let list = asked.clone();
        let (clock, passed) = clock();
        let ask: Ask = Arc::new(move |address| {
            list.lock().unwrap().push(address.into());
            Ok(reply(status, body))
        });
        (Upcitemdb::new(ask, clock), asked, passed)
    }

    #[test]
    fn a_barcode_gives_what_shops_call_it() {
        let (shops, asked, _) = answering(200, DISC);
        let (answer, keep) = shops.by_barcode("012345678905", &RUNNING).unwrap();
        let Answer::One(found) = answer else {
            panic!("{answer:?}")
        };
        assert_eq!(
            *found,
            Found {
                sources: vec!["upcitemdb".into()],
                media_type: MediaType::Film,
                title: Some("Made-up Film (DVD, 1999)".into()),
                subtitle: None,
                description: Some("A film.".into()),
                year: None,
                publisher: Some("A Studio".into()),
                format: None,
                genres: vec![],
                // The first that the app would ever fetch.
                cover_url: Some("https://shop.example/2.jpg".into()),
                series_id: None,
                series_name: None,
                critic_score: None,
                critic_source: None,
                extra_metadata: "{}".into(),
            }
        );
        assert_eq!(
            *asked.lock().unwrap(),
            ["https://api.upcitemdb.com/prod/trial/lookup?upc=012345678905"]
        );
        // MyMediaScanner's `UpcItemDto.toJson()`, so that either app can read the other's.
        let keep = keep.unwrap();
        assert_eq!(
            keep,
            r#"{"ean":"0012345678905","title":"Made-up Film (DVD, 1999)","description":"A film.","brand":"A Studio","category":"Media > DVDs & Videos","images":["http://shop.example/1.jpg","https://shop.example/2.jpg"]}"#
        );
        assert_eq!(kept(&keep), Some(*found));
    }

    #[test]
    fn the_first_is_taken_if_none_says_that_barcode() {
        let (shops, ..) = answering(200, DISC);
        let (answer, keep) = shops.by_barcode("4006381333931", &RUNNING).unwrap();
        let Answer::One(found) = answer else {
            panic!("{answer:?}")
        };
        assert_eq!(found.title.as_deref(), Some("Another Thing"));
        assert_eq!(
            keep.as_deref(),
            Some(
                r#"{"ean":"5555555555550","title":"Another Thing","description":null,"brand":null,"category":"Toys","images":null}"#
            )
        );
    }

    #[test]
    fn the_category_says_what_it_is() {
        for (category, media_type) in [
            ("Media > Books", MediaType::Book),
            ("Media > Music & Sound Recordings", MediaType::Music),
            ("CD & Vinyl", MediaType::Music),
            ("VINYL RECORDS", MediaType::Music),
            ("Software > Video Game Software", MediaType::Game),
            ("Media > DVDs & Videos", MediaType::Film),
            ("Movies & TV", MediaType::Film),
            ("Blu-ray Discs", MediaType::Film),
            ("Household Appliances", MediaType::Unknown),
            ("", MediaType::Unknown),
        ] {
            let found = kept(&format!(r#"{{"title":"X","category":"{category}"}}"#)).unwrap();
            assert_eq!(found.media_type, media_type, "{category}");
        }
        assert_eq!(kept("{}").unwrap().media_type, MediaType::Unknown);
        assert_eq!(kept("[]"), None);
    }

    #[test]
    fn nothing_and_trouble_are_told_apart() {
        let nothing = Ok((Answer::Nothing, None));
        let busy = |seconds| {
            Err(Trouble::Busy {
                again_in: Duration::from_secs(seconds),
            })
        };
        for (status, body, expected) in [
            (
                200,
                r#"{"code":"OK","total":0,"items":[]}"#,
                nothing.clone(),
            ),
            (200, r#"{"code":"OK"}"#, nothing.clone()),
            (404, r#"{"code":"NOT_FOUND"}"#, nothing.clone()),
            (400, r#"{"code":"INVALID_UPC"}"#, nothing.clone()),
            // A thing without a name is no help.
            (
                200,
                r#"{"items":[{"ean":"4006381333931","title":""}]}"#,
                nothing,
            ),
            (200, "<html>", Err(Trouble::Unreadable)),
            (429, r#"{"code":"TOO_FAST"}"#, busy(15 * 60)),
            // The day is used up, and it doesn't say when the next one starts.
            (429, r#"{"code":"EXCEED_LIMIT"}"#, busy(24 * 60 * 60)),
        ] {
            let (shops, ..) = answering(status, body);
            assert_eq!(
                shops.by_barcode("4006381333931", &RUNNING),
                expected,
                "{status} {body}"
            );
        }
        // The limit of the day is over tomorrow, not in 15 minutes.
        let ask: Ask = Arc::new(|_| {
            Ok(Reply {
                retry_after: Some("40000".into()),
                ..reply(429, r#"{"code":"EXCEED_LIMIT"}"#)
            })
        });
        let shops = Upcitemdb::new(ask, clock().0);
        assert_eq!(shops.by_barcode("4006381333931", &RUNNING), busy(40000));
    }

    #[test]
    fn it_is_asked_six_times_a_minute_at_most() {
        let (shops, asked, passed) = answering(404, "");
        for _ in 0..7 {
            shops.by_barcode("4006381333931", &RUNNING).unwrap();
        }
        assert_eq!(asked.lock().unwrap().len(), 7);
        assert!(*passed.lock().unwrap() >= Duration::from_secs(60));
    }
}
