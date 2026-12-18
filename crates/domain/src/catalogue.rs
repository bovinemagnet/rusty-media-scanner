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
    search_text: String,
    sort_title: String,
    sort_creator: String,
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
            search_text: String::new(),
            sort_title: String::new(),
            sort_creator: String::new(),
        };
        item.reindex();
        item
    }

    /// Call after changing searchable fields in a read model.
    pub fn reindex(&mut self) {
        self.sort_title = self.title.to_lowercase();
        self.sort_creator = self.creator.to_lowercase();
        self.search_text = format!("{} {} {}", self.sort_title, self.sort_creator, self.barcode);
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SortField {
    #[default]
    Title,
    Creator,
    MediaType,
    Year,
}

#[derive(Clone, Debug, Default)]
pub struct CollectionQuery {
    pub text: String,
    pub media_type: Option<MediaType>,
    pub sort: SortField,
    pub descending: bool,
}

/// Returns indices into an immutable snapshot. Run off the UI thread for large collections.
pub fn query(items: &[MediaSummary], query: &CollectionQuery) -> Vec<usize> {
    let text = query.text.trim().to_lowercase();
    let words: Vec<_> = text.split_whitespace().collect();
    let mut rows: Vec<_> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            query.media_type.is_none_or(|kind| kind == item.media_type)
                && words.iter().all(|word| item.search_text.contains(word))
        })
        .map(|(index, _)| index)
        .collect();
    rows.sort_unstable_by(|&a, &b| {
        let (a, b) = (&items[a], &items[b]);
        let order = match query.sort {
            SortField::Title => a.sort_title.cmp(&b.sort_title),
            SortField::Creator => a.sort_creator.cmp(&b.sort_creator),
            SortField::MediaType => a.media_type.cmp(&b.media_type),
            SortField::Year => a.year.cmp(&b.year),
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
    fn identity_survives_sort_and_disappears_when_filtered_out() {
        let items = fixtures();
        let rows = query(&items, &CollectionQuery::default());
        assert_eq!(rows, [1, 2, 0]);
        assert_eq!(selected_row(&items, &rows, "b"), Some(0));
        let reversed = query(
            &items,
            &CollectionQuery {
                descending: true,
                ..Default::default()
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
        let queries = [
            CollectionQuery::default(),
            CollectionQuery {
                text: "blue".into(),
                ..Default::default()
            },
            CollectionQuery {
                text: "björk 00042".into(),
                ..Default::default()
            },
            CollectionQuery {
                text: "千".into(),
                media_type: Some(MediaType::Film),
                ..Default::default()
            },
            CollectionQuery {
                media_type: Some(MediaType::Music),
                sort: SortField::Year,
                descending: true,
                ..Default::default()
            },
            CollectionQuery {
                sort: SortField::Creator,
                ..Default::default()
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
