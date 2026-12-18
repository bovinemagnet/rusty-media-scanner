//! Source-compatible shape detection; this deliberately does not claim checksum validation.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BarcodeType {
    Ean13,
    UpcA,
    Isbn13,
    Isbn10,
    ImdbId,
    Unknown,
}

/// Preserve leading zeroes and case. Repair an 11-digit UPC as the Flutter app does.
pub fn canonicalise(raw: &str) -> String {
    let mut value: String = raw
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    if value.len() == 11 && value.bytes().all(|c| c.is_ascii_digit()) {
        value.insert(0, '0');
    }
    value
}

pub fn cache_key(raw: &str) -> String {
    canonicalise(raw).to_uppercase()
}

pub fn detect(raw: &str) -> BarcodeType {
    let value = raw.trim();
    let bytes = value.as_bytes();
    if bytes.len() >= 9
        && bytes[..2].eq_ignore_ascii_case(b"tt")
        && bytes[2..].iter().all(u8::is_ascii_digit)
    {
        return BarcodeType::ImdbId;
    }
    if bytes.len() == 13 && bytes.iter().all(u8::is_ascii_digit) {
        return if value.starts_with("978") || value.starts_with("979") {
            BarcodeType::Isbn13
        } else {
            BarcodeType::Ean13
        };
    }
    if bytes.len() == 12 && bytes.iter().all(u8::is_ascii_digit) {
        return BarcodeType::UpcA;
    }
    if bytes.len() == 10
        && bytes[..9].iter().all(u8::is_ascii_digit)
        && (bytes[9].is_ascii_digit() || bytes[9].eq_ignore_ascii_case(&b'x'))
    {
        return BarcodeType::Isbn10;
    }
    BarcodeType::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_flutter_normalisation_and_shape_rules() {
        for (raw, canonical, kind) in [
            (
                " 978-0-141 03615-9\r\n",
                "9780141036159",
                BarcodeType::Isbn13,
            ),
            ("12345678901", "012345678901", BarcodeType::UpcA),
            ("001234567890", "001234567890", BarcodeType::UpcA),
            ("4006381333931", "4006381333931", BarcodeType::Ean13),
            ("0-8044-2957-x", "080442957x", BarcodeType::Isbn10),
            ("TT0133093", "TT0133093", BarcodeType::ImdbId),
            ("hello", "hello", BarcodeType::Unknown),
            ("", "", BarcodeType::Unknown),
            ("ééééé", "ééééé", BarcodeType::Unknown),
        ] {
            assert_eq!(canonicalise(raw), canonical);
            assert_eq!(detect(canonical), kind);
        }
        assert_eq!(cache_key("tt0133093"), cache_key(" TT0133093 "));
    }
}
