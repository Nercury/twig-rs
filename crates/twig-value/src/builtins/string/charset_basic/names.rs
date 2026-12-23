//! The charset names glibc knows in the oracle (`name_table.rs`), looked up by the key and the suffix
//! [`parse_name`] reads.

use super::super::iconv::{NameText, parse_name};
use super::codec::Charset;
use super::name_table::NAMES;

/// What a charset name refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lookup {
    /// A charset this module converts.
    Supported(Charset),
    /// A charset glibc knows and twig-rs does not convert.
    Unsupported,
    /// A name glibc does not know (`iconv_open()` fails with `EINVAL`).
    Unknown,
}

/// A parsed charset name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Name {
    /// The charset.
    pub(crate) lookup: Lookup,
    /// The suffix asks for //TRANSLIT.
    pub(crate) translit: bool,
    /// The suffix asks for //IGNORE.
    pub(crate) ignore: bool,
}

/// Parses a charset name as glibc does (the bytes up to the first NUL, which is all C sees).
pub(crate) fn parse(name: &[u8]) -> Name {
    let NameText {
        key,
        translit,
        ignore,
    } = parse_name(name);
    let lookup = if key.is_empty() {
        Lookup::Supported(Charset::Utf8)
    } else {
        match NAMES.binary_search_by(|(known, _)| known.as_bytes().cmp(&key)) {
            Ok(i) => NAMES[i].1.map_or(Lookup::Unsupported, Lookup::Supported),
            Err(_) => Lookup::Unknown,
        }
    };
    Name {
        lookup,
        translit,
        ignore,
    }
}

#[cfg(test)]
mod tests {
    use super::super::multibyte::Multibyte;
    use super::*;

    fn lookup(name: &[u8]) -> Lookup {
        parse(name).lookup
    }

    #[test]
    fn names() {
        assert_eq!(lookup(b"utf-8"), Lookup::Supported(Charset::Utf8));
        assert_eq!(lookup(b" UTF 8 "), Lookup::Supported(Charset::Utf8));
        assert_eq!(lookup(b""), Lookup::Supported(Charset::Utf8));
        assert_eq!(lookup(b"//IGNORE"), Lookup::Supported(Charset::Utf8));
        assert_eq!(lookup(b"UTF_8"), Lookup::Unknown);
        assert_eq!(lookup(b"/UTF-8"), Lookup::Unknown);
        assert_eq!(lookup(b"UTF-8/X"), Lookup::Unknown);
        assert_eq!(lookup(b"UTF-8//X"), Lookup::Supported(Charset::Utf8));
        assert_eq!(
            lookup(b"iso-10646/ucs4/ignore"),
            Lookup::Supported(Charset::Ucs4)
        );
        assert_eq!(lookup(b"ISO-10646,/UCS4"), Lookup::Unknown);
        assert_eq!(lookup(b"ASCII,/,"), Lookup::Supported(Charset::Ascii));
        assert_eq!(lookup(b"US, ,"), Lookup::Supported(Charset::Ascii));
        assert_eq!(lookup(b"US,("), Lookup::Unknown);
        assert_eq!(lookup(b"US,/("), Lookup::Unknown);
        assert_eq!(lookup(b"UTF-8/\x80/"), Lookup::Supported(Charset::Utf8));
        assert_eq!(lookup(b"latin1"), Lookup::Supported(Charset::Latin1));
        assert_eq!(lookup(b"UCS-2LE"), Lookup::Supported(Charset::Ucs2));
        assert_eq!(
            lookup(b"EUC-JP"),
            Lookup::Supported(Charset::Multibyte(Multibyte::EucJp))
        );
        assert_eq!(lookup(b"IBM930"), Lookup::Unsupported);
        assert_eq!(lookup(b"WCHAR_T"), Lookup::Unsupported);
        assert_eq!(lookup(b"NOPE"), Lookup::Unknown);
    }

    #[test]
    fn suffixes() {
        let flags = |name: &[u8]| {
            let n = parse(name);
            (n.translit, n.ignore)
        };
        assert_eq!(flags(b"ASCII//TRANSLIT//IGNORE"), (true, true));
        assert_eq!(flags(b"ASCII//ignore"), (false, true));
        assert_eq!(flags(b"ASCII//IGNORE,TRANSLIT"), (true, true));
        assert_eq!(flags(b"ASCII//IGNORE \t"), (false, true));
        assert_eq!(flags(b"ASCII// IGNORE"), (false, false));
        assert_eq!(flags(b"ASCII//IGNORE,"), (false, true));
        assert_eq!(flags(b"ASCII//IGNOREX"), (false, false));
        assert_eq!(flags(b"ISO-10646/UCS4/TRANSLIT"), (true, false));
        assert_eq!(flags(b"ASCII/IGNORE"), (false, false));
    }

    #[test]
    fn table_is_sorted() {
        assert!(
            NAMES
                .windows(2)
                .all(|w| w[0].0.as_bytes() < w[1].0.as_bytes())
        );
    }
}
