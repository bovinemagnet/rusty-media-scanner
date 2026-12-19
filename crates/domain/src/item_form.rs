//! What MyMediaScanner's `EditableMetadataForm` offers for each type of media.

use crate::catalogue::MediaType;

/// The name of the `subtitle` field, one column that means something different for each type.
pub fn subtitle_label(media_type: MediaType) -> &'static str {
    match media_type {
        MediaType::Music => "Artist",
        MediaType::Book => "Author",
        MediaType::Game => "Platform",
        _ => "Subtitle",
    }
}

/// Platforms offered for the subtitle of a game.
pub fn subtitle_suggestions(media_type: MediaType) -> &'static [&'static str] {
    match media_type {
        MediaType::Game => &["PS5", "PS4", "Xbox Series X|S", "Xbox One", "Switch", "PC"],
        _ => &[],
    }
}

pub fn format_suggestions(media_type: MediaType) -> &'static [&'static str] {
    match media_type {
        MediaType::Film | MediaType::Tv => &["DVD", "Blu-ray", "4K Blu-ray"],
        MediaType::Music => &["CD", "LP", "Cassette", "Digital"],
        MediaType::Book => &["Hardcover", "Paperback", "eBook", "Audiobook"],
        MediaType::Game => &["Disc", "Cartridge", "Digital"],
        MediaType::Unknown => &[],
    }
}

/// Resolutions to choose from: only for film and TV on DVD or Blu-ray, because other formats have
/// theirs in the name.
pub fn resolutions(media_type: MediaType, format: &str) -> &'static [&'static str] {
    if !matches!(media_type, MediaType::Film | MediaType::Tv) {
        return &[];
    }
    match format.trim().to_lowercase().as_str() {
        "dvd" => &["480p", "576p"],
        "blu-ray" | "bluray" | "blu ray" => &["720p", "1080p"],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use MediaType::*;

    #[test]
    fn the_form_follows_the_type_as_mymediascanners_does() {
        assert_eq!(
            MediaType::ALL.map(subtitle_label),
            [
                "Subtitle", "Subtitle", "Artist", "Author", "Platform", "Subtitle"
            ]
        );
        assert_eq!(
            MediaType::ALL.map(|t| format_suggestions(t).join(", ")),
            [
                "DVD, Blu-ray, 4K Blu-ray",
                "DVD, Blu-ray, 4K Blu-ray",
                "CD, LP, Cassette, Digital",
                "Hardcover, Paperback, eBook, Audiobook",
                "Disc, Cartridge, Digital",
                "",
            ]
        );
        assert_eq!(
            MediaType::ALL.map(|t| subtitle_suggestions(t).len()),
            [0, 0, 0, 0, 6, 0]
        );
        assert_eq!(subtitle_suggestions(Game)[2], "Xbox Series X|S");
    }

    #[test]
    fn resolutions_are_for_film_and_tv_on_dvd_or_blu_ray() {
        for (media_type, format, expected) in [
            (Film, "DVD", "480p 576p"),
            (Tv, " dvd ", "480p 576p"),
            (Film, "Blu-ray", "720p 1080p"),
            (Film, "BluRay", "720p 1080p"),
            (Film, "blu ray", "720p 1080p"),
            (Film, "4K Blu-ray", ""),
            (Film, "", ""),
            (Music, "DVD", ""),
            (Unknown, "DVD", ""),
        ] {
            assert_eq!(
                resolutions(media_type, format).join(" "),
                expected,
                "{media_type:?} {format:?}"
            );
        }
    }
}
