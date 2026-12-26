//! What a metadata service can answer, and MyMediaScanner's rules for choosing between answers.

use std::time::Duration;

use crate::barcode::{self, BarcodeType};
use crate::catalogue::MediaType;

/// The most that are offered to choose from.
pub const MOST_CANDIDATES: usize = 5;

/// A service that knows what a barcode is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    MusicBrainz,
    OpenLibrary,
    /// Shops' names for what they sell: the last to be asked.
    Upcitemdb,
}

impl Source {
    /// As MyMediaScanner stores it, in `source_apis` and `barcode_cache`.
    pub fn name(self) -> &'static str {
        match self {
            Self::MusicBrainz => "musicbrainz",
            Self::OpenLibrary => "open_library",
            Self::Upcitemdb => "upcitemdb",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::MusicBrainz => "MusicBrainz",
            Self::OpenLibrary => "Open Library",
            Self::Upcitemdb => "UPCitemdb",
        }
    }

    /// What it knows about, if that is one kind of thing.
    pub fn media_type(self) -> Option<MediaType> {
        match self {
            Self::MusicBrainz => Some(MediaType::Music),
            Self::OpenLibrary => Some(MediaType::Book),
            Self::Upcitemdb => None,
        }
    }

    /// Who is asked about a barcode of this kind, one after another until one knows it.
    /// MyMediaScanner asks more of them, which need a key. It also asks UPCitemdb about an IMDb ID,
    /// which isn't on anything that a shop sells.
    pub fn order(kind: BarcodeType) -> &'static [Self] {
        match kind {
            BarcodeType::Ean13 | BarcodeType::UpcA | BarcodeType::Unknown => {
                &[Self::MusicBrainz, Self::Upcitemdb]
            }
            BarcodeType::Isbn13 | BarcodeType::Isbn10 => &[Self::OpenLibrary, Self::Upcitemdb],
            BarcodeType::ImdbId => &[],
        }
    }

    /// Who is asked if this one doesn't know a barcode of this kind.
    pub fn after(self, kind: BarcodeType) -> Option<Self> {
        let mut order = Self::order(kind).iter().copied();
        order.find(|source| *source == self)?;
        order.next()
    }
}

/// Who gave the details, for the user. An imported library or batch also has services that this app
/// doesn't ask.
pub fn service_label(sources: &[String]) -> String {
    let label = |name: &String| match name.as_str() {
        "musicbrainz" => Source::MusicBrainz.label().into(),
        "open_library" => Source::OpenLibrary.label().into(),
        "discogs" => "Discogs".into(),
        "google_books" => "Google Books".into(),
        "igdb" => "IGDB".into(),
        "tmdb" => "TMDB".into(),
        "tvdb" => "TVDB".into(),
        "upcitemdb" => Source::Upcitemdb.label().into(),
        _ => name.clone(),
    };
    sources.iter().map(label).collect::<Vec<_>>().join(", ")
}

/// Why a service gave no answer. "Nothing found" is an answer, and isn't one of these.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// No network, or the service didn't answer in time.
    Unreachable,
    /// It was asked too often, or is overloaded. It isn't asked again until then.
    Busy { again_in: Duration },
    /// It refused the app, or its key.
    Refused,
    /// It answered with something that this app can't read.
    Unreadable,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// The service doesn't know it.
    Nothing,
    One(Box<Found>),
    /// The user has to choose. The likeliest first, and no more than [`MOST_CANDIDATES`].
    Several(Vec<Candidate>),
}

/// What was found, in the terms of the library's columns.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// The services it is from, as MyMediaScanner names them (`source_apis`). A batch that was imported
    /// can have some that aren't a [`Source`].
    pub sources: Vec<String>,
    pub media_type: MediaType,
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub description: Option<String>,
    pub year: Option<i64>,
    pub publisher: Option<String>,
    pub format: Option<String>,
    pub genres: Vec<String>,
    pub cover_url: Option<String>,
    pub series_id: Option<String>,
    pub series_name: Option<String>,
    pub critic_score: Option<f64>,
    pub critic_source: Option<String>,
    /// The `extra_metadata` column: a JSON object.
    pub extra_metadata: String,
}

/// One of several that it may be.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Candidate {
    /// The service's own ID for it.
    pub source_id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub year: Option<i64>,
    /// As the service gave it: `2001`, `2001-08` or `2001-08-27`.
    pub date: Option<String>,
    pub format: Option<String>,
    pub country: Option<String>,
    pub label: Option<String>,
    pub catalogue_number: Option<String>,
    pub track_count: Option<i64>,
    pub status: Option<String>,
    pub packaging: Option<String>,
    /// How sure the service is, up to 100.
    pub score: Option<i64>,
    /// All that the service has of it, if it sent that already.
    pub found: Option<Box<Found>>,
}

impl Candidate {
    fn is_official(&self) -> bool {
        let status = self.status.as_deref().unwrap_or_default();
        status.eq_ignore_ascii_case("official")
    }

    /// MyMediaScanner's `_rankMusicBrainzReleases`: the more complete, the higher.
    fn standing(&self) -> i64 {
        let format = self.format.as_deref().unwrap_or_default().to_lowercase();
        let said = |text: &Option<String>| text.as_ref().is_some_and(|text| !text.is_empty());
        let physical = ["cd", "vinyl", "cassette"]
            .iter()
            .any(|f| format.contains(f));
        [
            (self.is_official(), 40),
            (physical, 20),
            (self.catalogue_number.is_some(), 10),
            (self.label.is_some(), 10),
            (self.track_count.is_some_and(|count| count > 0), 10),
            (said(&self.date), 5),
            (said(&self.country), 5),
        ]
        .iter()
        .filter_map(|(has, worth)| has.then_some(worth))
        .sum::<i64>()
            + self.score.unwrap_or(0)
    }
}

/// The best first. Equals keep the service's order.
pub fn rank(mut candidates: Vec<Candidate>) -> Vec<Candidate> {
    candidates.sort_by_key(|candidate| std::cmp::Reverse(candidate.standing()));
    candidates
}

/// Whether the first of the ranked candidates can be taken without asking the user
/// (MyMediaScanner's `_shouldAutoAccept`): it is the only one, the only official one of the first
/// two, or the service itself is much surer of it.
pub fn first_is_clear(ranked: &[Candidate]) -> bool {
    match ranked {
        [] => false,
        [_] => true,
        [best, second, ..] => {
            let score = |candidate: &Candidate| candidate.score.unwrap_or(0);
            (best.is_official() && !second.is_official())
                || (score(best) >= 95 && score(best) - score(second) >= 20)
        }
    }
}

/// An item without a cover, and what a service can be asked for one with.
#[derive(Clone, Debug, PartialEq)]
pub struct Coverless {
    pub id: String,
    /// The service that knows this type of item.
    pub source: Source,
    /// Only if it is one that this service knows.
    pub barcode: Option<String>,
    pub title: String,
    pub creator: Option<String>,
    /// The MusicBrainz IDs of the release and its group, if the item was found there.
    pub release: Option<String>,
    pub release_group: Option<String>,
}

impl Coverless {
    /// `None` if no service here knows this type of item. Its barcode says nothing about that: a film's
    /// looks like an album's.
    pub fn new(id: &str, media_type: MediaType, barcode: &str, title: &str) -> Option<Self> {
        let sources = [Source::MusicBrainz, Source::OpenLibrary];
        let source = sources
            .into_iter()
            .find(|s| s.media_type() == Some(media_type))?;
        // One of an item that was added by hand is made up.
        let kind = barcode::detect(barcode);
        let is_known = kind != BarcodeType::Unknown && Source::order(kind).contains(&source);
        Some(Self {
            id: id.into(),
            source,
            barcode: is_known.then(|| barcode.trim().into()),
            title: title.into(),
            creator: None,
            release: None,
            release_group: None,
        })
    }

    /// Whether something with this title is certainly this item. A search finds titles that are only
    /// like it, and the same title by somebody else.
    pub fn is_called(&self, title: Option<&str>, creator: Option<&str>) -> bool {
        let is_same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
        let creators = self.creator.as_deref().zip(creator);
        title.is_some_and(|title| is_same(title, &self.title))
            && creators.is_none_or(|(ours, theirs)| is_same(ours, theirs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_has_a_name_for_the_user() {
        let label = |names: &[&str]| {
            service_label(&names.iter().map(|n| n.to_string()).collect::<Vec<_>>())
        };
        for source in [Source::MusicBrainz, Source::OpenLibrary] {
            assert_eq!(label(&[source.name()]), source.label());
        }
        assert_eq!(label(&["tmdb", "a later one"]), "TMDB, a later one");
        assert_eq!(label(&[]), "");
    }

    fn release(id: &str, status: &str, score: Option<i64>) -> Candidate {
        Candidate {
            source_id: id.into(),
            title: "An album".into(),
            status: Some(status.into()),
            score,
            ..Default::default()
        }
    }

    fn order(candidates: Vec<Candidate>) -> Vec<String> {
        rank(candidates).into_iter().map(|c| c.source_id).collect()
    }

    #[test]
    fn the_most_complete_official_release_comes_first() {
        let bootleg = release("bootleg", "Bootleg", Some(100));
        let bare = release("bare", "official", Some(100));
        let mut full = release("full", "Official", Some(95));
        full.format = Some("12\" Vinyl".into());
        full.label = Some("A label".into());
        full.catalogue_number = Some("CAT 1".into());
        full.track_count = Some(9);
        full.date = Some("1999-10".into());
        full.country = Some("GB".into());
        assert_eq!(
            order(vec![bootleg.clone(), bare.clone(), full]),
            ["full", "bare", "bootleg"]
        );
        // Each part counts for what it does in MyMediaScanner.
        type Change = fn(&mut Candidate);
        let parts: [(Change, i64); 6] = [
            (|c| c.format = Some("CD".into()), 20),
            (|c| c.label = Some("L".into()), 10),
            (|c| c.catalogue_number = Some("N".into()), 10),
            (|c| c.track_count = Some(1), 10),
            (|c| c.date = Some("in spring".into()), 5),
            (|c| c.country = Some("GB".into()), 5),
        ];
        for (change, worth) in parts {
            let mut better = release("better", "Official", Some(50));
            change(&mut better);
            let rival = |score| release("rival", "Official", Some(score));
            assert_eq!(
                order(vec![rival(50 + worth - 1), better.clone()])[0],
                "better"
            );
            assert_eq!(order(vec![better, rival(50 + worth + 1)])[0], "rival");
        }
        // Equals stay in the service's own order.
        let mut second = bare.clone();
        second.source_id = "second".into();
        assert_eq!(order(vec![bare, second]), ["bare", "second"]);
        // An empty text is no date and no country, but any label counts, as there.
        let mut empty = release("empty", "Official", Some(49));
        empty.date = Some("".into());
        empty.country = Some("".into());
        let rival = release("rival", "Official", Some(50));
        assert_eq!(order(vec![empty.clone(), rival.clone()])[0], "rival");
        empty.label = Some("".into());
        assert_eq!(order(vec![rival, empty])[0], "empty");
        let digital = Candidate {
            format: Some("Digital Media".into()),
            ..release("digital", "Official", Some(1))
        };
        assert_eq!(
            order(vec![release("none", "Official", Some(2)), digital])[0],
            "none"
        );
    }

    #[test]
    fn the_first_is_taken_only_if_it_is_clearly_the_one() {
        for (best, second, clear) in [
            (("Official", Some(60)), None, true),
            (("Bootleg", None), None, true),
            (("Official", Some(50)), Some(("Bootleg", Some(100))), true),
            (
                ("Official", Some(100)),
                Some(("Official", Some(100))),
                false,
            ),
            (("Official", Some(100)), Some(("Official", Some(80))), true),
            (("Official", Some(100)), Some(("Official", Some(81))), false),
            (("Official", Some(95)), Some(("Official", Some(75))), true),
            (("Official", Some(94)), Some(("Official", Some(10))), false),
            (("Bootleg", None), Some(("Bootleg", None)), false),
        ] {
            let mut ranked = vec![release("best", best.0, best.1)];
            ranked.extend(second.map(|(status, score)| release("second", status, score)));
            assert_eq!(first_is_clear(&ranked), clear, "{best:?} {second:?}");
        }
        assert!(!first_is_clear(&[]));
    }

    #[test]
    fn the_services_are_asked_in_turn() {
        use Source::{MusicBrainz, OpenLibrary, Upcitemdb};
        let anything = [MusicBrainz, Upcitemdb];
        let book = [OpenLibrary, Upcitemdb];
        for (kind, order) in [
            (BarcodeType::Ean13, &anything[..]),
            (BarcodeType::UpcA, &anything),
            (BarcodeType::Unknown, &anything),
            (BarcodeType::Isbn10, &book),
            (BarcodeType::Isbn13, &book),
            (BarcodeType::ImdbId, &[]),
        ] {
            assert_eq!(Source::order(kind), order, "{kind:?}");
        }
        assert_eq!(MusicBrainz.after(BarcodeType::Ean13), Some(Upcitemdb));
        assert_eq!(OpenLibrary.after(BarcodeType::Isbn13), Some(Upcitemdb));
        assert_eq!(Upcitemdb.after(BarcodeType::Ean13), None);
        assert_eq!(OpenLibrary.after(BarcodeType::Ean13), None);
    }

    #[test]
    fn a_cover_is_asked_of_the_service_for_the_type_and_not_for_the_barcode() {
        let ean = "4006381333931";
        for (media_type, barcode, expected) in [
            (
                MediaType::Music,
                ean,
                Some((Source::MusicBrainz, Some(ean))),
            ),
            (
                MediaType::Music,
                "012345678905",
                Some((Source::MusicBrainz, Some("012345678905"))),
            ),
            (
                MediaType::Book,
                "9780141036137",
                Some((Source::OpenLibrary, Some("9780141036137"))),
            ),
            (
                MediaType::Book,
                "080442957X",
                Some((Source::OpenLibrary, Some("080442957X"))),
            ),
            // One that the service doesn't know, or that says nothing to anybody, stays here.
            (
                MediaType::Music,
                "9780141036137",
                Some((Source::MusicBrainz, None)),
            ),
            (MediaType::Book, ean, Some((Source::OpenLibrary, None))),
            (
                MediaType::Music,
                "MANUAL-0190a7",
                Some((Source::MusicBrainz, None)),
            ),
            (MediaType::Music, "", Some((Source::MusicBrainz, None))),
            (MediaType::Film, ean, None),
            (MediaType::Tv, ean, None),
            (MediaType::Game, ean, None),
            (MediaType::Unknown, ean, None),
        ] {
            let item = Coverless::new("i", media_type, barcode, "T");
            let asked = item
                .as_ref()
                .map(|item| (item.source, item.barcode.as_deref()));
            assert_eq!(asked, expected, "{media_type:?} {barcode}");
        }
    }

    #[test]
    fn a_title_is_the_same_only_if_nothing_speaks_against_it() {
        let mut item = Coverless::new("i", MediaType::Music, "", " Homogenic").unwrap();
        item.creator = Some("Björk".into());
        assert!(item.is_called(Some("homogenic"), Some("BJÖRK ")));
        assert!(item.is_called(Some("Homogenic"), None));
        assert!(!item.is_called(Some("Homogenic"), Some("Somebody")));
        assert!(!item.is_called(Some("Homogenic Live"), Some("Björk")));
        assert!(!item.is_called(None, Some("Björk")));
        item.creator = None;
        assert!(item.is_called(Some("Homogenic"), Some("Somebody")));
    }
}
