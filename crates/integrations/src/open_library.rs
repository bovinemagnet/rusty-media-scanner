//! Books from Open Library, read as MyMediaScanner reads them (`OpenLibraryApi`, `OpenLibraryMapper`).

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use scanner_domain::catalogue::MediaType;
use scanner_domain::lookup::{Answer, Found, Source, Trouble};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::Url;

use crate::service::{Ask, Clock, Service};

const BOOKS: &str = "https://openlibrary.org/api/books";

/// It allows one request a second to a program that gives no way to reach its owner.
const EVERY: Duration = Duration::from_millis(1100);

pub struct OpenLibrary {
    books: Service,
}

impl OpenLibrary {
    pub fn new(ask: Ask, clock: Clock) -> Self {
        Self {
            books: Service::new(ask, EVERY, clock),
        }
    }

    /// The book with this ISBN, and what to keep for the next time (see [`kept`]). It blocks, for a
    /// second or so if it has to wait for its turn.
    pub fn by_isbn(
        &self,
        isbn: &str,
        stop: &AtomicBool,
    ) -> Result<(Answer, Option<String>), Trouble> {
        let key = format!("ISBN:{}", isbn.to_uppercase());
        let query = [("bibkeys", &*key), ("format", "json"), ("jscmd", "data")];
        let address = Url::parse_with_params(BOOKS, query).expect("it is the one above");
        let answer: Option<Map<String, Value>> = self.books.get(address.as_str(), stop)?;
        let entry = answer.and_then(|mut books| books.remove(&key));
        let Some(Value::Object(mut entry)) = entry else {
            return Ok((Answer::Nothing, None));
        };
        // They are one level down here, and beside the title in what is kept.
        if let Some(Value::Object(mut identifiers)) = entry.remove("identifiers") {
            for isbns in ["isbn_10", "isbn_13"] {
                entry.extend(identifiers.remove(isbns).map(|list| (isbns.into(), list)));
            }
        }
        let book: Book = serde_json::from_value(entry.into()).map_err(|_| Trouble::Unreadable)?;
        let keep = serde_json::to_string(&book).ok();
        Ok((Answer::One(Box::new(book.found())), keep))
    }
}

/// What [`OpenLibrary::by_isbn`] or MyMediaScanner kept, or `None` if it can't be read.
pub fn kept(json: &str) -> Option<Found> {
    let book: Book = serde_json::from_str(json).ok()?;
    Some(book.found())
}

/// The fields that MyMediaScanner keeps, in its order: a kept answer is this, written out.
#[derive(Deserialize, Serialize)]
struct Book {
    title: Option<String>,
    authors: Option<Vec<Named>>,
    publishers: Option<Vec<Named>>,
    publish_date: Option<String>,
    number_of_pages: Option<i64>,
    subjects: Option<Vec<Named>>,
    cover: Option<Cover>,
    isbn_10: Option<Vec<String>>,
    isbn_13: Option<Vec<String>>,
}

#[derive(Deserialize, Serialize)]
struct Named {
    name: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Cover {
    small: Option<String>,
    medium: Option<String>,
    large: Option<String>,
}

/// The `extra_metadata` that MyMediaScanner stores for a book, its keys in its order.
#[derive(Serialize)]
struct Extra<'a> {
    authors: Vec<Option<&'a str>>,
    isbn10: Option<&'a String>,
    isbn13: Option<&'a String>,
    page_count: Option<i64>,
}

impl Book {
    /// The first four digits in a row: the date is as the book has it, such as "October 12, 1979".
    fn year(&self) -> Option<i64> {
        let date = self.publish_date.as_ref()?.as_bytes();
        let year = date
            .windows(4)
            .find(|four| four.iter().all(u8::is_ascii_digit))?;
        std::str::from_utf8(year).ok()?.parse().ok()
    }

    fn found(&self) -> Found {
        let names = |list: &Option<Vec<Named>>| -> Vec<String> {
            let names = list.iter().flatten().filter_map(|named| named.name.clone());
            names.filter(|name| !name.is_empty()).collect()
        };
        let extra = Extra {
            authors: self
                .authors
                .iter()
                .flatten()
                .map(|author| author.name.as_deref())
                .collect(),
            isbn10: self.isbn_10.as_ref().and_then(|isbns| isbns.first()),
            isbn13: self.isbn_13.as_ref().and_then(|isbns| isbns.first()),
            page_count: self.number_of_pages,
        };
        let authors = names(&self.authors).join(", ");
        let cover = self.cover.as_ref();
        Found {
            source: Source::OpenLibrary,
            media_type: MediaType::Book,
            title: self.title.clone(),
            subtitle: (!authors.is_empty()).then_some(authors),
            year: self.year(),
            publisher: self
                .publishers
                .as_ref()
                .and_then(|publishers| publishers.first()?.name.clone()),
            format: None,
            genres: names(&self.subjects),
            cover_url: cover.and_then(|cover| cover.large.clone().or(cover.medium.clone())),
            series_id: None,
            series_name: None,
            extra_metadata: serde_json::to_string(&extra).expect("it is always JSON"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use scanner_domain::catalogue::MediaType;
    use serde_json::{Value, json};

    use super::*;
    use crate::service::Reply;

    const ISBN: &str = "9780330258647";
    static RUNNING: AtomicBool = AtomicBool::new(false);

    /// Open Library giving this answer, what it is asked, and how long it was waited for.
    fn library(
        status: u16,
        body: &str,
    ) -> (OpenLibrary, Arc<Mutex<Vec<String>>>, Arc<Mutex<Duration>>) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let waited = Arc::new(Mutex::new(Duration::ZERO));
        let (list, passed, read, start) = (
            asked.clone(),
            waited.clone(),
            waited.clone(),
            Instant::now(),
        );
        let body = body.to_string();
        let ask: Ask = Arc::new(move |address| {
            list.lock().unwrap().push(address.into());
            Ok(Reply {
                status,
                retry_after: None,
                body: body.clone(),
            })
        });
        let clock = Clock {
            now: Arc::new(move || start + *read.lock().unwrap()),
            wait: Arc::new(move |time| *passed.lock().unwrap() += time),
        };
        (OpenLibrary::new(ask, clock), asked, waited)
    }

    fn book(entry: Value) -> (Found, Option<String>) {
        let (library, ..) = library(200, &json!({ format!("ISBN:{ISBN}"): entry }).to_string());
        match library.by_isbn(ISBN, &RUNNING).unwrap() {
            (Answer::One(found), keep) => (*found, keep),
            other => panic!("{other:?}"),
        }
    }

    /// The book of MyMediaScanner's own tests.
    fn guide() -> Value {
        json!({
            "url": "https://example.com/book",
            "title": "The Hitchhiker's Guide to the Galaxy",
            "subtitle": "not read there either",
            "authors": [{"name": "Douglas Adams", "url": "https://example.com/da"}],
            "publishers": [{"name": "Pan Books"}],
            "publish_date": "October 12, 1979",
            "number_of_pages": 180,
            "subjects": [{"name": "Science Fiction", "url": "x"}, {"name": null}, {"name": ""}, {"name": "Humour"}],
            "cover": {"small": "https://example.com/S.jpg", "medium": "https://example.com/M.jpg", "large": "https://example.com/L.jpg"},
            "identifiers": {"isbn_10": ["0330258648"], "isbn_13": ["9780330258647"], "goodreads": ["1"]}
        })
    }

    #[test]
    fn a_book_is_read_as_mymediascanner_reads_it() {
        let (found, _) = book(guide());
        assert_eq!(
            found,
            Found {
                source: Source::OpenLibrary,
                media_type: MediaType::Book,
                title: Some("The Hitchhiker's Guide to the Galaxy".into()),
                subtitle: Some("Douglas Adams".into()),
                year: Some(1979),
                publisher: Some("Pan Books".into()),
                format: None,
                genres: vec!["Science Fiction".into(), "Humour".into()],
                cover_url: Some("https://example.com/L.jpg".into()),
                series_id: None,
                series_name: None,
                extra_metadata: r#"{"authors":["Douglas Adams"],"isbn10":"0330258648","isbn13":"9780330258647","page_count":180}"#.into(),
            }
        );
    }

    #[test]
    fn a_book_with_next_to_nothing_is_read_too() {
        let (found, _) = book(json!({"title": "Minimal Book"}));
        assert_eq!(found.title.as_deref(), Some("Minimal Book"));
        assert_eq!(
            (found.subtitle, found.year, found.cover_url),
            (None, None, None)
        );
        assert_eq!(
            found.extra_metadata,
            r#"{"authors":[],"isbn10":null,"isbn13":null,"page_count":null}"#
        );
        let (found, _) = book(json!({
            "authors": [{"name": "Terry Pratchett"}, {"name": null}, {"name": "Neil Gaiman"}],
            "publish_date": "c1990-91",
            "cover": {"medium": "https://example.com/M.jpg"}
        }));
        assert_eq!(
            found.subtitle.as_deref(),
            Some("Terry Pratchett, Neil Gaiman")
        );
        assert!(
            found
                .extra_metadata
                .starts_with(r#"{"authors":["Terry Pratchett",null,"Neil Gaiman"]"#)
        );
        assert_eq!(found.year, Some(1990));
        assert_eq!(
            found.cover_url.as_deref(),
            Some("https://example.com/M.jpg")
        );
        for (date, year) in [
            ("12/3/99", None),
            ("199", None),
            ("199٣", None),
            ("20011", Some(2001)),
        ] {
            assert_eq!(book(json!({"publish_date": date})).0.year, year, "{date}");
        }
    }

    #[test]
    fn what_is_kept_is_the_row_mymediascanner_writes() {
        // `OpenLibraryBookDto.toJson()`: every field in its order, with its nulls.
        let row = concat!(
            r#"{"title":"The Hitchhiker's Guide to the Galaxy","authors":[{"name":"Douglas Adams"}],"#,
            r#""publishers":[{"name":"Pan Books"}],"publish_date":"October 12, 1979","number_of_pages":180,"#,
            r#""subjects":[{"name":"Science Fiction"},{"name":null},{"name":""},{"name":"Humour"}],"#,
            r#""cover":{"small":"https://example.com/S.jpg","medium":"https://example.com/M.jpg","large":"https://example.com/L.jpg"},"#,
            r#""isbn_10":["0330258648"],"isbn_13":["9780330258647"]}"#
        );
        let (found, keep) = book(guide());
        assert_eq!(keep.as_deref(), Some(row));
        assert_eq!(kept(row), Some(found));
        assert_eq!(kept(r#"{"title":7}"#), None);
        let (_, keep) = book(json!({}));
        assert_eq!(
            keep.unwrap(),
            r#"{"title":null,"authors":null,"publishers":null,"publish_date":null,"number_of_pages":null,"subjects":null,"cover":null,"isbn_10":null,"isbn_13":null}"#
        );
    }

    #[test]
    fn it_is_asked_once_a_second_for_one_isbn_at_a_time() {
        let (library, asked, waited) = library(200, "{}");
        library.by_isbn(ISBN, &RUNNING).unwrap();
        library.by_isbn("080442957x", &RUNNING).unwrap();
        assert_eq!(
            *asked.lock().unwrap(),
            [
                "https://openlibrary.org/api/books?bibkeys=ISBN%3A9780330258647&format=json&jscmd=data",
                "https://openlibrary.org/api/books?bibkeys=ISBN%3A080442957X&format=json&jscmd=data",
            ]
        );
        assert!(*waited.lock().unwrap() >= Duration::from_secs(1));
    }

    #[test]
    fn a_failure_is_not_nothing() {
        for (status, body, expected) in [
            (200, "{}", Ok((Answer::Nothing, None))),
            (
                200,
                r#"{"ISBN:1":{"title":"Another"}}"#,
                Ok((Answer::Nothing, None)),
            ),
            (404, "", Ok((Answer::Nothing, None))),
            (200, "<html>", Err(Trouble::Unreadable)),
            (
                200,
                r#"{"ISBN:9780330258647":{"title":7}}"#,
                Err(Trouble::Unreadable),
            ),
            (403, "", Err(Trouble::Refused)),
            (500, "", Err(Trouble::Unreachable)),
        ] {
            assert_eq!(
                library(status, body).0.by_isbn(ISBN, &RUNNING),
                expected,
                "{body}"
            );
        }
    }
}
