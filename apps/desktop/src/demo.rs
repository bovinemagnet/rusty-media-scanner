//! Synthetic catalogue for feasibility testing. Never mixed with a user's database.
use scanner_domain::catalogue::{MediaSummary, MediaType};

pub fn catalogue(count: usize) -> Vec<MediaSummary> {
    let templates = [
        ("Kind of Blue", "Miles Davis", MediaType::Music, 1959, "CD"),
        (
            "Arrival",
            "Denis Villeneuve",
            MediaType::Film,
            2016,
            "Blu-ray",
        ),
        (
            "The Left Hand of Darkness",
            "Ursula K. Le Guin",
            MediaType::Book,
            1969,
            "Paperback",
        ),
        (
            "Breath of the Wild",
            "Nintendo",
            MediaType::Game,
            2017,
            "Switch",
        ),
        (
            "The Expanse",
            "Mark Fergus & Hawk Ostby",
            MediaType::Tv,
            2015,
            "Blu-ray",
        ),
        ("Homogenic", "Björk", MediaType::Music, 1997, "CD"),
        (
            "千と千尋の神隠し",
            "宮崎 駿",
            MediaType::Film,
            2001,
            "Blu-ray",
        ),
        (
            "Unidentified release",
            "Unknown creator",
            MediaType::Unknown,
            2020,
            "Unknown",
        ),
    ];
    (0..count).map(|index| {
        let (title, creator, kind, year, format) = templates[index % templates.len()];
        let title = if index < templates.len() { title.into() } else { format!("{title} · edition {:05}", index / templates.len() + 1) };
        let mut item = MediaSummary::new(format!("demo-{index:06}"), title, creator.into(), kind);
        item.year = Some(year);
        // These are identifiers for synthetic rows, not purported valid product barcodes.
        item.barcode = format!("DEMO{index:09}");
        item.format = format.into();
        // Synthetic dates, newest first: one a minute back from 2026-12-01 00:00 UTC.
        item.date_added = 1_796_083_200_000 - index as i64 * 60_000;
        item.user_rating = (index % 3 != 2).then(|| (index % 11) as f64 / 2.0);
        // Synthetic genres, by media type; unknown items have none.
        let genres: &[&str] = match kind {
            MediaType::Music => &["Electronic", "Jazz"],
            MediaType::Film | MediaType::Tv => &["Drama", "Science fiction"],
            MediaType::Book => &["Fantasy", "Science fiction"],
            MediaType::Game => &["Adventure"],
            MediaType::Unknown => &[],
        };
        item.genres = genres.iter().map(|g| g.to_string()).collect();
        item.description = "A synthetic catalogue entry for testing the desktop interface. Search, sort, resize columns, and use the arrow keys to explore. Demo edits last only for this session.".into();
        item.reindex();
        item
    }).collect()
}
