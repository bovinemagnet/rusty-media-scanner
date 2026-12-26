//! MyMediaScanner's barcode rules: detection is by shape, and `check_digit_fits` only backs a warning.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BarcodeType {
    Ean13,
    UpcA,
    Isbn13,
    Isbn10,
    ImdbId,
    Unknown,
}

impl BarcodeType {
    /// As MyMediaScanner stores it (`BarcodeType.name`).
    pub fn name(self) -> &'static str {
        match self {
            Self::Ean13 => "ean13",
            Self::UpcA => "upcA",
            Self::Isbn13 => "isbn13",
            Self::Isbn10 => "isbn10",
            Self::ImdbId => "imdbId",
            Self::Unknown => "unknown",
        }
    }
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

/// What was typed or scanned, normalised, or `None` if it isn't a barcode: digits of any length, an
/// ISBN-10 or an IMDb ID. MyMediaScanner's field drops every other character, and so reads a code out
/// of any text that has digits in it.
pub fn read(raw: &str) -> Option<String> {
    let code = canonicalise(raw);
    let digits = !code.is_empty() && code.bytes().all(|c| c.is_ascii_digit());
    (digits || detect(&code) != BarcodeType::Unknown).then_some(code)
}

/// Whether two codes are of the same product: MyMediaScanner's rule inside a batch, which ignores
/// case and leading zeroes. A scanner may send a UPC-A with 11, 12 or 13 digits.
pub fn is_same(one: &str, other: &str) -> bool {
    let (one, other) = (cache_key(one), cache_key(other));
    let one = one.trim_start_matches('0');
    !one.is_empty() && one == other.trim_start_matches('0')
}

/// False if the last character of an EAN-13, UPC-A or ISBN doesn't follow from the others, as when
/// one was mistyped. Other codes have none, or none that their length tells.
pub fn check_digit_fits(code: &str) -> bool {
    let digits = code.bytes().map(|c| match c {
        b'x' | b'X' => 10,
        c => u32::from(c.wrapping_sub(b'0')),
    });
    match detect(code) {
        BarcodeType::Ean13 | BarcodeType::UpcA | BarcodeType::Isbn13 => {
            let sum: u32 = digits
                .rev()
                .zip([1, 3].into_iter().cycle())
                .map(|(d, w)| d * w)
                .sum();
            sum.is_multiple_of(10)
        }
        BarcodeType::Isbn10 => {
            let sum: u32 = digits.rev().zip(1..).map(|(d, w)| d * w).sum();
            sum.is_multiple_of(11)
        }
        BarcodeType::ImdbId | BarcodeType::Unknown => true,
    }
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

    #[test]
    fn the_stored_names_are_mymediascanners() {
        for (code, name) in [
            ("4006381333931", "ean13"),
            ("012345678905", "upcA"),
            ("9780141036144", "isbn13"),
            ("080442957X", "isbn10"),
            ("tt0133093", "imdbId"),
            ("96385074", "unknown"),
        ] {
            assert_eq!(detect(code).name(), name);
        }
    }

    #[test]
    fn a_code_is_read_whole_or_not_at_all() {
        for (raw, code) in [
            (" 978-0-14-103614-4\r\n", Some("9780141036144")),
            ("0000000000017", Some("0000000000017")),
            ("12345678905", Some("012345678905")),
            ("0-8044-2957-x", Some("080442957x")),
            ("TT0133093", Some("TT0133093")),
            // EAN-8 and other lengths have no name of their own, but they are still barcodes.
            ("96385074", Some("96385074")),
            ("", None),
            (" - ", None),
            ("Solaris", None),
            ("tt123", None),
            ("X", None),
            ("https://example.com/9780141036144", None),
            ("٣٤٥", None),
        ] {
            assert_eq!(read(raw).as_deref(), code, "{raw:?}");
        }
    }

    #[test]
    fn one_product_is_the_same_however_its_code_was_written() {
        for (one, other) in [
            ("12345678905", "012345678905"),
            ("0012345678905", "012345678905"),
            ("978-0-14-103614-4", "9780141036144"),
            ("080442957x", "080442957X"),
            ("tt0133093", "TT0133093"),
        ] {
            assert!(is_same(one, other), "{one} {other}");
            assert!(is_same(other, one), "{other} {one}");
        }
        assert!(!is_same("5012345678900", "5012345678917"));
        // An item without a barcode is never a match.
        assert!(!is_same("", ""));
        assert!(!is_same("000", ""));
    }

    #[test]
    fn a_wrong_check_digit_is_noticed_where_there_is_one() {
        for code in [
            "4006381333931",
            "012345678905",
            "9780141036144",
            "0141036141",
            "080442957X",
            "080442957x",
        ] {
            assert!(check_digit_fits(code), "{code}");
        }
        for code in [
            "4006381333932",
            "012345678906",
            "9780141036145",
            "0141036142",
            "0804429570",
            // Two digits the wrong way round.
            "4006383133931",
        ] {
            assert!(!check_digit_fits(code), "{code}");
        }
        for code in ["tt0133093", "96385075", "123"] {
            assert!(check_digit_fits(code), "{code}: none to check");
        }
    }
}
