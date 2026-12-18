//! Read models and query semantics. Persistence and GUI types do not belong here.

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum MediaType {
    Film,
    Tv,
    Music,
    Book,
    Game,
    Unknown,
}

impl MediaType {
    pub const ALL: [Self; 6] = [
        Self::Film,
        Self::Tv,
        Self::Music,
        Self::Book,
        Self::Game,
        Self::Unknown,
    ];

    /// Reads `media_items.media_type` as MyMediaScanner's `MediaType.fromString` does: lower-cased,
    /// and anything else (such as the legacy `dvd`, or `''` from a sync pull) is `Unknown`. The stored
    /// text itself is never rewritten.
    pub fn from_stored(stored: &str) -> Self {
        match stored.to_lowercase().as_str() {
            "film" => Self::Film,
            "tv" => Self::Tv,
            "music" => Self::Music,
            "book" => Self::Book,
            "game" => Self::Game,
            _ => Self::Unknown,
        }
    }

    /// MyMediaScanner's Dart enum name, which its collection sorts by.
    pub fn name(self) -> &'static str {
        match self {
            Self::Film => "film",
            Self::Tv => "tv",
            Self::Music => "music",
            Self::Book => "book",
            Self::Game => "game",
            Self::Unknown => "unknown",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Film => "Film",
            Self::Tv => "TV",
            Self::Music => "Music",
            Self::Book => "Book",
            Self::Game => "Game",
            Self::Unknown => "Unknown",
        }
    }
}

/// A collection row, not the complete persisted media-item model.
#[derive(Clone, Debug)]
pub struct MediaSummary {
    pub id: String,
    pub title: String,
    pub creator: String,
    pub media_type: MediaType,
    pub year: Option<u16>,
    pub barcode: String,
    pub format: String,
    pub description: String,
    /// `media_items.date_added`: Unix time in milliseconds.
    pub date_added: i64,
    /// `media_items.user_rating`, on a 0–5 scale.
    pub user_rating: Option<f64>,
    search_text: String,
    sort_title: String,
    sort_creator: String,
    sort_format: String,
}

impl MediaSummary {
    pub fn new(id: String, title: String, creator: String, media_type: MediaType) -> Self {
        let mut item = Self {
            id,
            title,
            creator,
            media_type,
            year: None,
            barcode: String::new(),
            format: String::new(),
            description: String::new(),
            date_added: 0,
            user_rating: None,
            search_text: String::new(),
            sort_title: String::new(),
            sort_creator: String::new(),
            sort_format: String::new(),
        };
        item.reindex();
        item
    }

    /// Call after changing searchable fields in a read model.
    pub fn reindex(&mut self) {
        self.sort_title = self.title.to_lowercase();
        self.sort_creator = self.creator.to_lowercase();
        self.sort_format = self.format.to_lowercase();
        self.search_text = format!("{} {} {}", self.sort_title, self.sort_creator, self.barcode);
    }
}

/// MyMediaScanner's collection sorts: text is compared lower-cased, a missing year or rating reads
/// as 0, and the media type sorts by its stored name. Creator and format are sorted here by their
/// own text; in MyMediaScanner those two headers fall back to the date added.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SortField {
    #[default]
    DateAdded,
    Title,
    Creator,
    MediaType,
    Format,
    Year,
    UserRating,
}

/// How `query` matches its text. Full-text search, when there is an index, goes through `ranked`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextMatch {
    /// Every word, anywhere in the title, creator or barcode (the demo's search).
    #[default]
    Words,
    /// The text, lower-cased and untrimmed, inside the title: MyMediaScanner's search for text
    /// too short for its full-text index (`watchAll`).
    Title,
}

/// The default is MyMediaScanner's: newest first.
#[derive(Clone, Debug)]
pub struct CollectionQuery {
    pub text: String,
    pub text_match: TextMatch,
    pub media_type: Option<MediaType>,
    pub sort: SortField,
    pub descending: bool,
}

impl Default for CollectionQuery {
    fn default() -> Self {
        Self {
            text: String::new(),
            text_match: TextMatch::Words,
            media_type: None,
            sort: SortField::DateAdded,
            descending: true,
        }
    }
}

/// Whether MyMediaScanner would search `text` with its full-text index: two or more UTF-16 units
/// after trimming, as Dart counts `String.length`. Shorter text uses `TextMatch::Title`.
pub fn uses_full_text(text: &str) -> bool {
    text.trim().encode_utf16().count() >= 2
}

/// Rows for full-text results, in the index's rank order (MyMediaScanner ignores the chosen sort
/// here). The media type is filtered afterwards, as MyMediaScanner does; IDs that aren't among
/// `items`, such as wishlist items, are dropped.
pub fn ranked(items: &[MediaSummary], ids: &[String], media_type: Option<MediaType>) -> Vec<usize> {
    let index: std::collections::HashMap<&str, usize> = items
        .iter()
        .enumerate()
        .map(|(ix, item)| (item.id.as_str(), ix))
        .collect();
    ids.iter()
        .filter_map(|id| index.get(id.as_str()).copied())
        .filter(|&ix| media_type.is_none_or(|kind| kind == items[ix].media_type))
        .collect()
}

/// Returns indices into an immutable snapshot. Run off the UI thread for large collections.
pub fn query(items: &[MediaSummary], query: &CollectionQuery) -> Vec<usize> {
    let text = query.text.trim().to_lowercase();
    let words: Vec<_> = text.split_whitespace().collect();
    let title_text = query.text.to_lowercase();
    let mut rows: Vec<_> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            query.media_type.is_none_or(|kind| kind == item.media_type)
                && match query.text_match {
                    TextMatch::Words => words.iter().all(|word| item.search_text.contains(word)),
                    // Text that trims to nothing is no search, as in MyMediaScanner.
                    TextMatch::Title => text.is_empty() || item.sort_title.contains(&title_text),
                }
        })
        .map(|(index, _)| index)
        .collect();
    rows.sort_unstable_by(|&a, &b| {
        let (a, b) = (&items[a], &items[b]);
        let order = match query.sort {
            SortField::DateAdded => a.date_added.cmp(&b.date_added),
            SortField::Title => a.sort_title.cmp(&b.sort_title),
            SortField::Creator => a.sort_creator.cmp(&b.sort_creator),
            SortField::MediaType => a.media_type.name().cmp(b.media_type.name()),
            SortField::Format => a.sort_format.cmp(&b.sort_format),
            SortField::Year => a.year.unwrap_or(0).cmp(&b.year.unwrap_or(0)),
            SortField::UserRating => a
                .user_rating
                .unwrap_or(0.0)
                .total_cmp(&b.user_rating.unwrap_or(0.0)),
        };
        // A deterministic ID tie-break prevents jumping rows across refreshes.
        let order = order.then_with(|| a.id.cmp(&b.id));
        if query.descending {
            order.reverse()
        } else {
            order
        }
    });
    rows
}

pub fn selected_row(items: &[MediaSummary], rows: &[usize], id: &str) -> Option<usize> {
    rows.iter().position(|&row| items[row].id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_media_types_read_as_mymediascanner_reads_them() {
        // `MediaType.fromString`: lower-cased, and anything unknown (such as the legacy `dvd`) is Unknown.
        for (stored, kind) in [
            ("film", MediaType::Film),
            ("TV", MediaType::Tv),
            ("Music", MediaType::Music),
            ("book", MediaType::Book),
            ("game", MediaType::Game),
            ("unknown", MediaType::Unknown),
            ("dvd", MediaType::Unknown),
            ("", MediaType::Unknown),
        ] {
            assert_eq!(MediaType::from_stored(stored), kind, "{stored:?}");
        }
    }

    fn fixtures() -> Vec<MediaSummary> {
        let mut items = vec![
            MediaSummary::new("a".into(), "Échos".into(), "Björk".into(), MediaType::Music),
            MediaSummary::new(
                "b".into(),
                "Arrival".into(),
                "Denis Villeneuve".into(),
                MediaType::Film,
            ),
            MediaSummary::new(
                "c".into(),
                "Arrival".into(),
                "ABBA".into(),
                MediaType::Music,
            ),
        ];
        items[0].barcode = "001234567890".into();
        items[0].reindex();
        items
    }

    #[test]
    fn combines_case_insensitive_terms_with_category_and_preserves_barcode_zeroes() {
        let items = fixtures();
        assert_eq!(
            query(
                &items,
                &CollectionQuery {
                    text: "ÉCHOS BJÖRK".into(),
                    ..Default::default()
                }
            ),
            [0]
        );
        assert_eq!(
            query(
                &items,
                &CollectionQuery {
                    text: "001234".into(),
                    ..Default::default()
                }
            ),
            [0]
        );
        assert_eq!(
            query(
                &items,
                &CollectionQuery {
                    text: "Arrival".into(),
                    media_type: Some(MediaType::Music),
                    ..Default::default()
                }
            ),
            [2]
        );
    }

    #[test]
    fn sorts_as_mymediascanner_sorts_its_collection() {
        let default = CollectionQuery::default();
        assert_eq!(
            (default.sort, default.descending),
            (SortField::DateAdded, true),
            "newest first, as in MyMediaScanner"
        );
        let mut items = vec![
            MediaSummary::new("a".into(), "beta".into(), "Zed".into(), MediaType::Tv),
            MediaSummary::new("b".into(), "Alpha".into(), "adams".into(), MediaType::Book),
            MediaSummary::new("c".into(), "gamma".into(), "".into(), MediaType::Unknown),
        ];
        (
            items[0].date_added,
            items[1].date_added,
            items[2].date_added,
        ) = (300, 100, 200);
        items[0].user_rating = Some(4.5);
        items[1].user_rating = Some(0.0);
        items[0].year = Some(1999);
        items[0].format = "vinyl".into();
        items[1].format = "Blu-ray".into();
        items[2].format = "CD".into();
        for item in &mut items {
            item.reindex();
        }
        let sorted = |sort, descending| {
            query(
                &items,
                &CollectionQuery {
                    sort,
                    descending,
                    ..Default::default()
                },
            )
        };
        assert_eq!(query(&items, &default), [0, 2, 1], "newest first");
        assert_eq!(sorted(SortField::DateAdded, false), [1, 2, 0]);
        assert_eq!(sorted(SortField::Title, false), [1, 0, 2], "lower-cased");
        assert_eq!(sorted(SortField::Creator, false), [2, 1, 0], "lower-cased");
        assert_eq!(sorted(SortField::Format, false), [1, 2, 0], "lower-cased");
        assert_eq!(
            sorted(SortField::MediaType, false),
            [1, 0, 2],
            "by the stored name (book, tv, unknown), not the declaration order"
        );
        assert_eq!(
            sorted(SortField::Year, false),
            [1, 2, 0],
            "no year reads as 0"
        );
        assert_eq!(
            sorted(SortField::UserRating, false),
            [1, 2, 0],
            "no rating reads as 0, so it ties with 0.0 and the ID decides"
        );
        assert_eq!(sorted(SortField::UserRating, true), [0, 2, 1]);
    }

    #[test]
    fn search_takes_mymediascanners_three_paths() {
        // Full text from two UTF-16 units, after trimming, as Dart counts `length`.
        assert!(!uses_full_text(" a "));
        assert!(!uses_full_text("千"));
        assert!(uses_full_text("ab"));
        assert!(uses_full_text("🎵"), "one character, two UTF-16 units");
        let items = fixtures();
        // Ranked IDs come back in their own order; a type filter applies afterwards, and IDs that
        // aren't loaded (the wishlist) are dropped.
        let ids = [
            "c".to_owned(),
            "x".to_owned(),
            "a".to_owned(),
            "b".to_owned(),
        ];
        assert_eq!(ranked(&items, &ids, None), [2, 0, 1]);
        assert_eq!(ranked(&items, &ids, Some(MediaType::Music)), [2, 0]);
        // Shorter text matches inside the title only, lower-cased, with the chosen sort.
        let short = |text: &str| {
            query(
                &items,
                &CollectionQuery {
                    text: text.into(),
                    text_match: TextMatch::Title,
                    sort: SortField::Title,
                    descending: false,
                    ..Default::default()
                },
            )
        };
        assert_eq!(short("r"), [1, 2], "Arrival twice, by title then ID");
        assert_eq!(short("É"), [0], "lower-cased: Échos");
        assert!(
            short("b").is_empty(),
            "creators aren't searched: Björk, ABBA"
        );
        // Text that trims to nothing is no search at all in MyMediaScanner, not a search for spaces.
        assert_eq!(short(" "), [1, 2, 0]);
        assert_eq!(short("  "), [1, 2, 0]);
    }

    #[test]
    fn identity_survives_sort_and_disappears_when_filtered_out() {
        let items = fixtures();
        let by_title = CollectionQuery {
            sort: SortField::Title,
            descending: false,
            ..Default::default()
        };
        let rows = query(&items, &by_title);
        assert_eq!(rows, [1, 2, 0]);
        assert_eq!(selected_row(&items, &rows, "b"), Some(0));
        let reversed = query(
            &items,
            &CollectionQuery {
                descending: true,
                ..by_title.clone()
            },
        );
        assert_eq!(selected_row(&items, &reversed, "b"), Some(2));
        let filtered = query(
            &items,
            &CollectionQuery {
                media_type: Some(MediaType::Music),
                ..Default::default()
            },
        );
        assert_eq!(selected_row(&items, &filtered, "b"), None);
    }

    #[test]
    fn handles_empty_and_no_match_results() {
        assert!(query(&[], &CollectionQuery::default()).is_empty());
        assert!(
            query(
                &fixtures(),
                &CollectionQuery {
                    text: "no such title".into(),
                    ..Default::default()
                }
            )
            .is_empty()
        );
    }

    /// N03 measurement, not a regression test. Run in release:
    /// `cargo test -p scanner-domain --release -- --ignored --nocapture n03`
    #[test]
    #[ignore = "performance measurement; run explicitly in a release build"]
    fn n03_query_latency_over_10k_and_100k_items() {
        use std::time::{Duration, Instant};
        const TITLES: [&str; 6] = [
            "Kind of Blue",
            "Arrival",
            "The Left Hand of Darkness",
            "Homogenic",
            "千と千尋の神隠し",
            "Échos",
        ];
        const CREATORS: [&str; 6] = [
            "Miles Davis",
            "Denis Villeneuve",
            "Ursula K. Le Guin",
            "Björk",
            "宮崎 駿",
            "Unknown creator",
        ];
        // Pinned to the queries behind the Phase 0 baseline: ascending by title unless stated.
        let base = CollectionQuery {
            sort: SortField::Title,
            descending: false,
            ..Default::default()
        };
        let queries = [
            base.clone(),
            CollectionQuery {
                text: "blue".into(),
                ..base.clone()
            },
            CollectionQuery {
                text: "björk 00042".into(),
                ..base.clone()
            },
            CollectionQuery {
                text: "千".into(),
                media_type: Some(MediaType::Film),
                ..base.clone()
            },
            CollectionQuery {
                media_type: Some(MediaType::Music),
                sort: SortField::Year,
                descending: true,
                ..base.clone()
            },
            CollectionQuery {
                sort: SortField::Creator,
                ..base.clone()
            },
        ];
        let mut p95_10k = Duration::ZERO;
        for count in [10_000, 100_000] {
            let items: Vec<_> = (0..count)
                .map(|i| {
                    let mut item = MediaSummary::new(
                        format!("id-{i:06}"),
                        format!("{} · edition {i:05}", TITLES[i % 6]),
                        CREATORS[(i / 6) % 6].into(),
                        MediaType::ALL[i % 6],
                    );
                    item.year = Some(1950 + (i % 75) as u16);
                    item.barcode = format!("{:012}", i * 7919);
                    item.reindex();
                    item
                })
                .collect();
            let mut samples: Vec<Duration> = (0..20)
                .flat_map(|_| {
                    queries
                        .iter()
                        .map(|q| {
                            let start = Instant::now();
                            std::hint::black_box(query(&items, q));
                            start.elapsed()
                        })
                        .collect::<Vec<_>>()
                })
                .collect();
            samples.sort();
            let (p50, p95) = (
                samples[samples.len() / 2],
                samples[samples.len() * 95 / 100],
            );
            println!(
                "N03 {count} items: {} samples, p50 {p50:?}, p95 {p95:?}, max {:?}",
                samples.len(),
                samples.last().unwrap()
            );
            if count == 10_000 {
                p95_10k = p95;
            }
        }
        assert!(
            p95_10k <= Duration::from_millis(150),
            "N03 target is p95 within 150 ms at 10,000 items"
        );
    }
}
