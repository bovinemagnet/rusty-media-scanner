//! Books from Open Library, read as MyMediaScanner reads them (`OpenLibraryApi`, `OpenLibraryMapper`).

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use scanner_domain::catalogue::MediaType;
use scanner_domain::lookup::{self, Answer, Candidate, Coverless, Found, Source, Trouble};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::Url;

use crate::service::{Ask, Clock, Service};

const BOOKS: &str = "https://openlibrary.org/api/books";
const SEARCH: &str = "https://openlibrary.org/search.json";
/// All that is read of a book found by its title, in [`Work`]'s order.
const FIELDS: &str = "key,title,author_name,first_publish_year,cover_i,isbn,subject,publisher";
/// How many of its subjects are taken for genres, as in MyMediaScanner: a book can have hundreds.
const MOST_SUBJECTS: usize = 10;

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

    /// Where there is a cover for an item, if there is one that is certainly of it: of the book with its
    /// ISBN, or else of the only one with its title. It blocks, as [`Self::by_isbn`] does.
    pub fn cover_for(
        &self,
        item: &Coverless,
        stop: &AtomicBool,
    ) -> Result<Option<String>, Trouble> {
        if let Some(isbn) = &item.barcode
            && let (Answer::One(book), _) = self.by_isbn(isbn, stop)?
            && book.cover_url.is_some()
        {
            return Ok(book.cover_url);
        }
        Ok(match self.by_title(&item.title, stop)? {
            Answer::One(book)
                if item.is_called(book.title.as_deref(), book.subtitle.as_deref()) =>
            {
                book.cover_url
            }
            _ => None,
        })
    }

    /// Books with a title like this one, in the service's order, each with all that there is of it. It
    /// blocks, as [`Self::by_isbn`] does.
    pub fn by_title(&self, title: &str, stop: &AtomicBool) -> Result<Answer, Trouble> {
        let limit = lookup::MOST_CANDIDATES.to_string();
        let query = [("title", title), ("limit", &*limit), ("fields", FIELDS)];
        let address = Url::parse_with_params(SEARCH, query).expect("it is the one above");
        let answer: Option<Works> = self.books.get(address.as_str(), stop)?;
        let works = answer.and_then(|works| works.docs).unwrap_or_default();
        Ok(match &works[..] {
            [] => Answer::Nothing,
            [only] => Answer::One(Box::new(only.found())),
            several => {
                let several = several.iter().take(lookup::MOST_CANDIDATES);
                Answer::Several(several.map(Work::candidate).collect())
            }
        })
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

#[derive(Deserialize)]
struct Works {
    docs: Option<Vec<Work>>,
}

/// A book in all its editions.
#[derive(Deserialize)]
struct Work {
    key: Option<String>,
    title: Option<String>,
    author_name: Option<Vec<String>>,
    first_publish_year: Option<i64>,
    cover_i: Option<i64>,
    isbn: Option<Vec<String>>,
    subject: Option<Vec<String>>,
    publisher: Option<Vec<String>>,
}

/// The `extra_metadata` that MyMediaScanner stores for a book found by its title. The ISBNs may be of
/// any edition.
#[derive(Serialize)]
struct WorkExtra<'a> {
    authors: &'a [String],
    isbn10: Option<&'a String>,
    isbn13: Option<&'a String>,
    open_library_key: Option<&'a String>,
}

impl Work {
    fn found(&self) -> Found {
        let isbn = |length| {
            let mut isbns = self.isbn.iter().flatten();
            isbns.find(|isbn| isbn.chars().count() == length)
        };
        let authors = self.author_name.as_deref().unwrap_or_default();
        let extra = WorkExtra {
            authors,
            isbn10: isbn(10),
            isbn13: isbn(13),
            open_library_key: self.key.as_ref(),
        };
        let subjects = self.subject.iter().flatten().take(MOST_SUBJECTS);
        let cover = |id| format!("https://covers.openlibrary.org/b/id/{id}-L.jpg");
        Found {
            sources: vec![Source::OpenLibrary.name().into()],
            description: None,
            critic_score: None,
            critic_source: None,
            media_type: MediaType::Book,
            title: self.title.clone(),
            subtitle: joined(authors),
            year: self.first_publish_year,
            publisher: self.publisher.iter().flatten().next().cloned(),
            format: None,
            genres: subjects.cloned().collect(),
            cover_url: self.cover_i.map(cover),
            series_id: None,
            series_name: None,
            extra_metadata: serde_json::to_string(&extra).expect("it is always JSON"),
        }
    }

    fn candidate(&self) -> Candidate {
        let found = self.found();
        Candidate {
            source_id: self.key.clone().unwrap_or_default(),
            title: found.title.clone().unwrap_or_default(),
            subtitle: found.subtitle.clone(),
            year: found.year,
            found: Some(Box::new(found)),
            ..Default::default()
        }
    }
}

/// The names there are, in one line.
fn joined(names: &[String]) -> Option<String> {
    let names = names.iter().filter(|name| !name.is_empty());
    let line = names.cloned().collect::<Vec<_>>().join(", ");
    (!line.is_empty()).then_some(line)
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
        let cover = self.cover.as_ref();
        Found {
            sources: vec![Source::OpenLibrary.name().into()],
            description: None,
            critic_score: None,
            critic_source: None,
            media_type: MediaType::Book,
            title: self.title.clone(),
            subtitle: joined(&names(&self.authors)),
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

    use scanner_domain::catalogue::MediaType;
    use serde_json::{Value, json};

    use super::*;
    use crate::service::tests::{clock, reply};

    const ISBN: &str = "9780330258647";
    static RUNNING: AtomicBool = AtomicBool::new(false);

    type Asked = Arc<Mutex<Vec<String>>>;

    /// Open Library giving this answer, what it is asked, and how long it was waited for.
    fn library(status: u16, body: &str) -> (OpenLibrary, Asked, Arc<Mutex<Duration>>) {
        let asked = Asked::default();
        let (list, answer) = (asked.clone(), reply(status, body));
        let ask: Ask = Arc::new(move |address| {
            list.lock().unwrap().push(address.into());
            Ok(answer.clone())
        });
        let (clock, waited) = clock();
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
                sources: vec![Source::OpenLibrary.name().into()],
                description: None,
                critic_score: None,
                critic_source: None,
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

    #[test]
    fn a_book_found_by_title_is_read_as_mymediascanner_reads_it() {
        let subjects: Vec<_> = (1..=12).map(|n| format!("S{n}")).collect();
        let answer = json!({"numFound": 1, "docs": [{
            "key": "/works/OL1W", "title": "Good Omens", "author_name": ["Terry Pratchett", "", "Neil Gaiman"],
            "first_publish_year": 1990, "cover_i": 42, "isbn": ["123", "9780552137034", "0552137030", "9780060853983"],
            "subject": subjects, "publisher": ["Corgi", "Gollancz"]
        }]});
        let (library, asked, _) = library(200, &answer.to_string());
        let Answer::One(found) = library.by_title("Good & Omens", &RUNNING).unwrap() else {
            panic!("there is one");
        };
        assert_eq!(
            *asked.lock().unwrap(),
            [
                "https://openlibrary.org/search.json?title=Good+%26+Omens&limit=5&fields=key%2Ctitle%2Cauthor_name%2Cfirst_publish_year%2Ccover_i%2Cisbn%2Csubject%2Cpublisher"
            ]
        );
        assert_eq!(
            *found,
            Found {
                sources: vec![Source::OpenLibrary.name().into()],
                description: None,
                critic_score: None,
                critic_source: None,
                media_type: MediaType::Book,
                title: Some("Good Omens".into()),
                subtitle: Some("Terry Pratchett, Neil Gaiman".into()),
                year: Some(1990),
                publisher: Some("Corgi".into()),
                format: None,
                genres: subjects[..10].to_vec(),
                cover_url: Some("https://covers.openlibrary.org/b/id/42-L.jpg".into()),
                series_id: None,
                series_name: None,
                extra_metadata: r#"{"authors":["Terry Pratchett","","Neil Gaiman"],"isbn10":"0552137030","isbn13":"9780552137034","open_library_key":"/works/OL1W"}"#.into(),
            }
        );
    }

    #[test]
    fn several_books_come_whole_so_that_none_is_asked_for_again() {
        let answer = r#"{"docs":[{"key":"/works/a","title":"A Book","author_name":["W"],"first_publish_year":1979},{},{},{},{},{}]}"#;
        let Answer::Several(books) = library(200, answer).0.by_title("x", &RUNNING).unwrap() else {
            panic!("there are six");
        };
        assert_eq!(books.len(), 5);
        assert_eq!(
            (
                &*books[0].source_id,
                &*books[0].title,
                books[0].subtitle.as_deref(),
                books[0].year
            ),
            ("/works/a", "A Book", Some("W"), Some(1979))
        );
        assert_eq!(
            books[0].found.as_ref().unwrap().title.as_deref(),
            Some("A Book")
        );
        assert_eq!(
            books[1].found.as_ref().unwrap().extra_metadata,
            r#"{"authors":[],"isbn10":null,"isbn13":null,"open_library_key":null}"#
        );
        for (body, expected) in [
            (r#"{"docs":[]}"#, Ok(Answer::Nothing)),
            ("{}", Ok(Answer::Nothing)),
            ("[", Err(Trouble::Unreadable)),
        ] {
            assert_eq!(
                library(200, body).0.by_title("x", &RUNNING),
                expected,
                "{body}"
            );
        }
    }

    #[test]
    fn a_title_and_an_isbn_wait_for_the_same_turn() {
        let (library, _, waited) = library(200, "{}");
        library.by_isbn(ISBN, &RUNNING).unwrap();
        library.by_title("x", &RUNNING).unwrap();
        assert!(*waited.lock().unwrap() >= Duration::from_secs(1));
    }

    #[test]
    fn a_books_cover_is_looked_for_by_isbn_and_then_by_title() {
        let mut item = Coverless::new("i", MediaType::Book, ISBN, "Good Omens").unwrap();
        item.creator = Some("Terry Pratchett".into());
        let isbn = |entry: Value| json!({ format!("ISBN:{ISBN}"): entry });
        let bare = isbn(json!({"title": "Good Omens"}));
        let work =
            |author: &str| json!({"title": "Good Omens", "author_name": [author], "cover_i": 42});
        let two = json!({"docs": [work("Terry Pratchett"), work("Terry Pratchett")]});
        for (by_isbn, by_title, expected, requests) in [
            (
                isbn(guide()),
                json!({}),
                Some("https://example.com/L.jpg"),
                1,
            ),
            (
                bare.clone(),
                json!({"docs": [work("Terry Pratchett")]}),
                Some("https://covers.openlibrary.org/b/id/42-L.jpg"),
                2,
            ),
            (
                json!({}),
                json!({"docs": [work("Terry Pratchett")]}),
                Some("https://covers.openlibrary.org/b/id/42-L.jpg"),
                2,
            ),
            (json!({}), json!({"docs": [work("Somebody")]}), None, 2),
            (bare, two, None, 2),
        ] {
            let asked = Asked::default();
            let list = asked.clone();
            let ask: Ask = Arc::new(move |address| {
                list.lock().unwrap().push(address.into());
                let answer = if address.contains("search.json") {
                    &by_title
                } else {
                    &by_isbn
                };
                Ok(reply(200, &answer.to_string()))
            });
            let books = OpenLibrary::new(ask, clock().0);
            assert_eq!(
                books.cover_for(&item, &RUNNING),
                Ok(expected.map(Into::into))
            );
            assert_eq!(asked.lock().unwrap().len(), requests);
        }
        let (books, ..) = library(500, "");
        assert_eq!(books.cover_for(&item, &RUNNING), Err(Trouble::Unreachable));
    }
}
