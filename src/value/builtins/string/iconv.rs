//! `iconv()` (reference/php/stdlib.md §7): Twig's `convert_encoding` filter, the escaper's charset conversions and
//! the other callables that convert from and to the environment's charset.
//!
//! PHP's `iconv()` hands the conversion to the C library's `iconv(3)`, glibc 2.41 in the oracle. Here a whole
//! `iconv()` builtin (PHP's argument handling, output buffer loop, notices and `false`, on top of a model of the C
//! library) is an [`IconvBackend`], and code that converts on behalf of a template takes the backend to use: twig's
//! `Environment` holds one.
//!
//! - [`Utf8Iconv`], the default, knows one charset, UTF-8, and does with it what glibc does. Any other name throws
//!   `Error: iconv(): conversion of charset "X" is not supported by twig-rs` (reference/deviations.md).
//! - `BasicIconv`, with the `true-twig` feature, is the clean-room converter of `charset_basic`: UTF-8, UTF-16,
//!   UTF-32, UCS-2 and UCS-4 with their byte-order variants, ASCII, ISO-8859-1, 218 single-byte charsets (ISO-8859,
//!   Windows, IBM PC, EBCDIC, KOI8, Mac, the ISO 646 variants, ...), the CJK multi-byte charsets (Shift_JIS, CP932,
//!   EUC-JP, EUC-JP-MS, GBK, GB18030, GB 2312, Big5, Big5-HKSCS, EUC-KR, UHC, Johab, EUC-TW) and ISO-2022-JP,
//!   ISO-2022-JP-2 and ISO-2022-KR, under every name glibc gives them (1,093 of its 1,180), byte for byte like the
//!   oracle. Any other charset glibc knows (ISO-2022-CN, UTF-7, JIS X 0213, the EBCDIC double-byte charsets, ...)
//!   throws the same `Error`, and so do the conversions between GB 2312 and GBK or Big5, which glibc does with modules
//!   of their own; a name glibc does not know behaves as in PHP (the `Wrong encoding` warning, then `false`). It
//!   contains no glibc code.
//! - A host can implement the trait for the charsets it needs.
//!
//! Charset names are read the way glibc's `iconv_open()` reads them in the oracle (all of it observed black-box, see
//! tests/vectors/value/string/charset_basic/names.gen.php):
//!
//! - a name is `A`, `A/B` or `A/B/C`, split at the first two slashes; `A/B` names the charset (glibc lists a few as
//!   `A/B/`, for example `ISO-10646/UCS4/`), `C` is the suffix of error handlers (only read for the target);
//! - trailing commas and white space are removed from `B`, and from `A` when nothing else is left of `B`; then every
//!   byte other than ASCII letters, digits and `-.:_,` is dropped and letters are upper-cased (so a comma before a
//!   dropped byte stays, and a `B` of dropped bytes only leaves `A` as it is);
//! - an empty `A` and `B` mean the locale's charset, UTF-8 under the oracle's `LC_CTYPE=C.UTF-8`;
//! - the suffix is a list separated by `,` and `/`; an item `TRANSLIT` or `IGNORE` (any case, followed by nothing
//!   but white space) turns the handler on, anything else is ignored.

use std::fmt;

use super::str_param;
use crate::value::diag::Diagnostics;
use crate::value::error::{PhpError, PhpResult};
use crate::value::string::PhpString;
use crate::value::value::Value;

#[cfg(feature = "true-twig")]
pub use super::charset_basic::{iconv, iconv_bytes};

/// An implementation of PHP's `iconv()` builtin: what converts strings between charsets for twig's callables
/// (`convert_encoding`, the escaping strategies under a charset other than UTF-8, `reverse`, `shuffle`, `random`).
///
/// A backend reproduces `PHP_FUNCTION(iconv)` (PHPSRC/ext/iconv/iconv.c) on top of a model of the C library's
/// `iconv(3)`: `Some(converted)`, or `None` (PHP's `false`) after the warning or notice PHP raises, reported to the
/// diagnostics sink. A charset the backend does not convert throws `Error: iconv(): conversion of charset "X" is not
/// supported by twig-rs` (reference/deviations.md) instead of guessing.
///
/// Environments share their backend between threads. Every call is a conversion of its own, like PHP's, which opens
/// an iconv descriptor per call: a backend keeps no state from one call to the next.
pub trait IconvBackend: fmt::Debug + Send + Sync {
    /// `iconv($from, $to, $string)` on PHP strings: the body of `PHP_FUNCTION(iconv)` after argument parsing.
    ///
    /// # Errors
    ///
    /// The `Error` for a charset the backend does not convert, and diagnostics the sink turns into exceptions.
    fn iconv_bytes(
        &self,
        from: &[u8],
        to: &[u8],
        string: &[u8],
        diag: &mut dyn Diagnostics,
    ) -> PhpResult<Option<PhpString>>;

    /// Whether the backend knows the charset at all. Twig's escaper has charsets of its own (`htmlspecialchars()`); an
    /// environment and its escaper refuse a charset the backend does not know, so that one answer holds everywhere.
    /// By default every name is let through, and [`iconv_bytes`](Self::iconv_bytes) decides.
    fn knows(&self, charset: &[u8]) -> bool {
        let _ = charset;
        true
    }

    /// PHP's `iconv(string $from_encoding, string $to_encoding, string $string): string|false`, `None` being `false`:
    /// the arguments parsed in coercive mode (`Z_PARAM_STR` for each, in order), then
    /// [`iconv_bytes`](Self::iconv_bytes).
    ///
    /// # Errors
    ///
    /// The arguments' `TypeError`s and the deprecations the sink turns into exceptions, then the errors of
    /// [`iconv_bytes`](Self::iconv_bytes).
    fn iconv(
        &self,
        from_encoding: &Value,
        to_encoding: &Value,
        string: &Value,
        diag: &mut dyn Diagnostics,
    ) -> PhpResult<Option<PhpString>> {
        let from = str_param(from_encoding, "iconv", 1, "from_encoding", diag)?;
        let to = str_param(to_encoding, "iconv", 2, "to_encoding", diag)?;
        let string = str_param(string, "iconv", 3, "string", diag)?;
        self.iconv_bytes(&from, &to, &string, diag)
    }
}

/// The default backend: UTF-8, the only charset of twig-rs unless the exact ones are asked for.
///
/// Converting UTF-8 to UTF-8 is what PHP code uses to check a string or, with `//IGNORE`, to clean it. The rules are
/// glibc's: overlong forms and surrogates are illegal, the 4- to 6-byte forms above U+10FFFF are not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Utf8Iconv;

impl IconvBackend for Utf8Iconv {
    fn iconv_bytes(
        &self,
        from: &[u8],
        to: &[u8],
        string: &[u8],
        diag: &mut dyn Diagnostics,
    ) -> PhpResult<Option<PhpString>> {
        if names_too_long(from, to, diag)? {
            return Ok(None);
        }
        let (from, to) = (c_str(from), c_str(to));
        for name in [from, to] {
            if !self.knows(name) {
                return Err(unsupported(name));
            }
        }
        if std::str::from_utf8(string).is_ok() {
            return Ok(Some(PhpString::from(string)));
        }
        let ignore = parse_name(to).ignore;
        let mut out = Vec::with_capacity(string.len());
        let mut illegal = false;
        let mut pos = 0;
        while pos < string.len() {
            match utf8_sequence(&string[pos..]) {
                Utf8Sequence::Char(_, len) => {
                    out.extend_from_slice(&string[pos..pos + len]);
                    pos += len;
                }
                Utf8Sequence::Incomplete => {
                    diag.notice(INCOMPLETE)?;
                    return Ok(None);
                }
                Utf8Sequence::Invalid => {
                    illegal = true;
                    if !ignore {
                        break;
                    }
                    pos += 1;
                }
            }
        }
        // glibc leaves the bytes out and still reports them; PHP forgives that for the suffixes it recognises
        if illegal && !(ignore && php_check_ignore(to)) {
            diag.notice(ILLEGAL)?;
            return Ok(None);
        }
        Ok(Some(PhpString::from(out)))
    }

    fn knows(&self, charset: &[u8]) -> bool {
        matches!(
            parse_name(c_str(charset)).key.as_slice(),
            b"" | b"UTF-8" | b"UTF8" | b"ISO-10646/UTF-8" | b"ISO-10646/UTF8" | b"ISO-IR-193"
        )
    }
}

/// `ICONV_CSNMAXLEN` (PHPSRC/ext/iconv/php_iconv.h): charset names must be shorter.
const ICONV_CSNMAXLEN: usize = 64;

/// `PHP_ICONV_ERR_ILLEGAL_CHAR` and `PHP_ICONV_ERR_ILLEGAL_SEQ` (`_php_iconv_show_error()`, PHPSRC/ext/iconv/iconv.c).
pub(super) const INCOMPLETE: &str =
    "iconv(): Detected an incomplete multibyte character in input string";
/// See [`INCOMPLETE`].
pub(super) const ILLEGAL: &str = "iconv(): Detected an illegal character in input string";

/// The first check of `PHP_FUNCTION(iconv)`: whether a charset name is too long, after PHP's warning.
pub(super) fn names_too_long(
    from: &[u8],
    to: &[u8],
    diag: &mut dyn Diagnostics,
) -> PhpResult<bool> {
    let too_long = from.len() >= ICONV_CSNMAXLEN || to.len() >= ICONV_CSNMAXLEN;
    if too_long {
        diag.warn(format!(
            "iconv(): Encoding parameter exceeds the maximum allowed length of {ICONV_CSNMAXLEN} characters"
        ))?;
    }
    Ok(too_long)
}

/// `_php_check_ignore()` (PHPSRC/ext/iconv/iconv.c, compiled in because glibc's //IGNORE makes `iconv()` fail):
/// whether the target name ends in `//IGNORE` or `//IGNORE//TRANSLIT`, case-sensitively.
pub(super) fn php_check_ignore(charset: &[u8]) -> bool {
    (charset.len() >= 9 && charset.ends_with(b"//IGNORE"))
        || (charset.len() >= 19 && charset.ends_with(b"//IGNORE//TRANSLIT"))
}

/// The bytes before the first NUL.
pub(super) fn c_str(s: &[u8]) -> &[u8] {
    memchr::memchr(0, s).map_or(s, |end| &s[..end])
}

/// The `Error` for a charset twig-rs does not convert (reference/deviations.md).
pub fn unsupported(charset: &[u8]) -> PhpError {
    PhpError::error(PhpString::concat(&[
        b"iconv(): conversion of charset \"",
        charset,
        b"\" is not supported by twig-rs",
    ]))
}

/// What glibc makes of the bytes at the start of a non-empty UTF-8 input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Utf8Sequence {
    /// A code point (up to 31 bits) and its length in bytes.
    Char(u32, usize),
    /// The first byte is illegal here.
    Invalid,
    /// The input ends inside of a sequence that is right so far.
    Incomplete,
}

/// Reads one sequence (RFC 3629, with the 4- to 6-byte forms above U+10FFFF glibc accepts).
pub(super) fn utf8_sequence(input: &[u8]) -> Utf8Sequence {
    let b0 = input[0];
    let (need, min, init) = match b0 {
        0x00..=0x7F => return Utf8Sequence::Char(u32::from(b0), 1),
        0xC2..=0xDF => (1, 0x80, u32::from(b0 & 0x1F)),
        0xE0..=0xEF => (2, 0x800, u32::from(b0 & 0x0F)),
        0xF0..=0xF7 => (3, 0x1_0000, u32::from(b0 & 0x07)),
        0xF8..=0xFB => (4, 0x20_0000, u32::from(b0 & 0x03)),
        0xFC..=0xFD => (5, 0x400_0000, u32::from(b0 & 0x01)),
        _ => return Utf8Sequence::Invalid,
    };
    let available = input.len() - 1;
    for &b in &input[1..=need.min(available)] {
        if b & 0xC0 != 0x80 {
            return Utf8Sequence::Invalid;
        }
    }
    if available < need {
        return Utf8Sequence::Incomplete;
    }
    let c = input[1..=need]
        .iter()
        .fold(init, |acc, &b| (acc << 6) | u32::from(b & 0x3F));
    if c < min || (0xD800..=0xDFFF).contains(&c) {
        return Utf8Sequence::Invalid;
    }
    Utf8Sequence::Char(c, need + 1)
}

/// The text of a charset name (see the module documentation).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct NameText {
    /// The charset, upper-cased and without what glibc drops; empty for the locale's charset.
    pub(super) key: Vec<u8>,
    /// The suffix asks for //TRANSLIT.
    #[cfg_attr(not(feature = "true-twig"), allow(dead_code))]
    pub(super) translit: bool,
    /// The suffix asks for //IGNORE.
    pub(super) ignore: bool,
}

/// Parses a charset name as glibc does (the bytes up to the first NUL, which is all C sees).
pub(super) fn parse_name(name: &[u8]) -> NameText {
    let (a, rest) = split_slash(name);
    let (b, suffix) = rest.map_or((&[][..], None), split_slash);
    let b = trim_end(b, b",");
    let key = if b.is_empty() {
        normalize(trim_end(a, b","))
    } else {
        let mut key = normalize(a);
        let b = normalize(b);
        if !b.is_empty() {
            key.push(b'/');
            key.extend_from_slice(&b);
        }
        key
    };
    let (mut translit, mut ignore) = (false, false);
    for item in suffix
        .unwrap_or_default()
        .split(|&b| b == b',' || b == b'/')
    {
        let item = trim_end(item, b"");
        translit |= item.eq_ignore_ascii_case(b"TRANSLIT");
        ignore |= item.eq_ignore_ascii_case(b"IGNORE");
    }
    NameText {
        key,
        translit,
        ignore,
    }
}

fn split_slash(s: &[u8]) -> (&[u8], Option<&[u8]>) {
    match memchr::memchr(b'/', s) {
        Some(i) => (&s[..i], Some(&s[i + 1..])),
        None => (s, None),
    }
}

/// `s` without trailing white space (C's `isspace()`) and bytes of `also`.
fn trim_end<'a>(s: &'a [u8], also: &[u8]) -> &'a [u8] {
    let end = s
        .iter()
        .rposition(|b| {
            !matches!(b, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r') && !also.contains(b)
        })
        .map_or(0, |i| i + 1);
    &s[..end]
}

fn normalize(part: &[u8]) -> Vec<u8> {
    part.iter()
        .filter(|&&b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b':' | b'_' | b','))
        .map(u8::to_ascii_uppercase)
        .collect()
}

/// The exact backend: `charset_basic`, the clean-room `iconv()` for the Unicode charsets, ASCII, ISO-8859-1, the
/// single-byte charsets, the CJK multi-byte charsets and three ISO-2022 charsets (see the module documentation).
#[cfg(feature = "true-twig")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct BasicIconv;

#[cfg(feature = "true-twig")]
impl IconvBackend for BasicIconv {
    fn iconv_bytes(
        &self,
        from: &[u8],
        to: &[u8],
        string: &[u8],
        diag: &mut dyn Diagnostics,
    ) -> PhpResult<Option<PhpString>> {
        iconv_bytes(from, to, string, diag)
    }

    fn iconv(
        &self,
        from_encoding: &Value,
        to_encoding: &Value,
        string: &Value,
        diag: &mut dyn Diagnostics,
    ) -> PhpResult<Option<PhpString>> {
        iconv(from_encoding, to_encoding, string, diag)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::diag::{Diagnostic, Level};

    /// A backend with only the required method: the provided `iconv()` parses the arguments like PHP.
    #[derive(Debug)]
    struct Echo;

    impl IconvBackend for Echo {
        fn iconv_bytes(
            &self,
            from: &[u8],
            to: &[u8],
            string: &[u8],
            _diag: &mut dyn Diagnostics,
        ) -> PhpResult<Option<PhpString>> {
            Ok(Some(PhpString::concat(&[from, b">", to, b":", string])))
        }
    }

    #[test]
    fn provided_iconv_parses_arguments_like_php() {
        let mut diag: Vec<Diagnostic> = Vec::new();
        let converted = Echo
            .iconv(&Value::from("a"), &Value::Int(7), &Value::Null, &mut diag)
            .unwrap();
        assert_eq!(converted.unwrap().as_bytes(), b"a>7:");
        assert_eq!(
            diag,
            [Diagnostic::new(
                Level::Deprecated,
                "iconv(): Passing null to parameter #3 ($string) of type string is deprecated"
            )]
        );
        let error = Echo
            .iconv(
                &Value::Array(crate::value::Array::new()),
                &Value::from("b"),
                &Value::from("c"),
                &mut diag,
            )
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "TypeError: iconv(): Argument #1 ($from_encoding) must be of type string, array given"
        );
    }

    #[cfg(feature = "true-twig")]
    #[test]
    fn the_exact_backend_is_the_clean_room_converter() {
        let backend: &dyn IconvBackend = &BasicIconv;
        let mut diag: Vec<Diagnostic> = Vec::new();
        let latin1 = backend
            .iconv_bytes(b"UTF-8", b"ISO-8859-1", "\u{e9}".as_bytes(), &mut diag)
            .unwrap();
        assert_eq!(latin1.unwrap().as_bytes(), b"\xe9");
        let error = backend
            .iconv(
                &Value::from("UTF-8"),
                &Value::from("IBM930"),
                &Value::from("a"),
                &mut diag,
            )
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Error: iconv(): conversion of charset \"IBM930\" is not supported by twig-rs"
        );
        assert!(diag.is_empty());
    }

    fn convert(
        backend: &dyn IconvBackend,
        from: &str,
        to: &str,
        string: &[u8],
    ) -> (Result<Option<Vec<u8>>, String>, Vec<Diagnostic>) {
        let mut diag: Vec<Diagnostic> = Vec::new();
        let result = backend
            .iconv_bytes(from.as_bytes(), to.as_bytes(), string, &mut diag)
            .map(|converted| converted.map(|s| s.as_bytes().to_vec()))
            .map_err(|error| error.message_lossy().into());
        (result, diag)
    }

    /// The oracle's answers (PHP 8.5.13 on glibc 2.41).
    #[test]
    fn utf8_to_utf8() {
        let ok = |s: &[u8]| (Ok(Some(s.to_vec())), vec![]);
        let failed = |message: &str| (Ok(None), vec![Diagnostic::new(Level::Notice, message)]);
        for (string, plain, ignore) in [
            (
                "ok é€😀".as_bytes(),
                ok("ok é€😀".as_bytes()),
                ok("ok é€😀".as_bytes()),
            ),
            (b"", ok(b""), ok(b"")),
            (b"a\xffb", failed(ILLEGAL), ok(b"ab")),
            (b"ab\xff", failed(ILLEGAL), ok(b"ab")),
            (b"ab\xe2\x82", failed(INCOMPLETE), failed(INCOMPLETE)),
            (b"a\xe2\x82b", failed(ILLEGAL), ok(b"ab")),
            (b"a\xed\xa0\x80b", failed(ILLEGAL), ok(b"ab")),
            (b"\xc0\xafx", failed(ILLEGAL), ok(b"x")),
            (b"\xff\xfea\xe2\x28\xa1z", failed(ILLEGAL), ok(b"a(z")),
            (
                b"a\xf4\x90\x80\x80b",
                ok(b"a\xf4\x90\x80\x80b"),
                ok(b"a\xf4\x90\x80\x80b"),
            ),
            (b"a\xf0\x9fzz", failed(ILLEGAL), ok(b"azz")),
        ] {
            assert_eq!(
                convert(&Utf8Iconv, "UTF-8", "utf8", string),
                plain,
                "{string:x?}"
            );
            assert_eq!(
                convert(&Utf8Iconv, "UTF-8", "UTF-8//TRANSLIT", string),
                plain,
                "{string:x?}"
            );
            assert_eq!(
                convert(&Utf8Iconv, "utf8", "UTF-8//IGNORE", string),
                ignore,
                "{string:x?}"
            );
        }
    }

    #[test]
    fn utf8_is_the_only_charset() {
        for name in [
            "",
            "UTF-8",
            "utf8",
            " Utf-8 ",
            "UTF-8//",
            "ISO-10646/UTF8/",
            "ISO-IR-193",
        ] {
            assert!(Utf8Iconv.knows(name.as_bytes()), "{name}");
        }
        for (from, to, refused) in [
            ("UTF-8", "ISO-8859-1", "ISO-8859-1"),
            ("ASCII", "UTF-16", "ASCII"),
            ("UTF-8", "UTF_8", "UTF_8"),
        ] {
            assert!(!Utf8Iconv.knows(refused.as_bytes()));
            assert_eq!(
                convert(&Utf8Iconv, from, to, b"a").0.unwrap_err(),
                format!("iconv(): conversion of charset \"{refused}\" is not supported by twig-rs")
            );
        }
    }

    /// The clean-room converter, checked against the oracle on its own, does the same with UTF-8: every string of up to
    /// four of the bytes that matter, with every kind of suffix.
    #[cfg(feature = "true-twig")]
    #[test]
    fn utf8_agrees_with_the_clean_room_converter() {
        const BYTES: [u8; 14] = [
            b'a', 0x80, 0x9F, 0xA0, 0xBF, 0xC1, 0xC3, 0xE0, 0xED, 0xF0, 0xF4, 0xF8, 0xFD, 0xFF,
        ];
        let targets = [
            "UTF-8",
            "UTF-8//IGNORE",
            "UTF-8//ignore",
            "UTF-8//IGNORE//TRANSLIT",
            "UTF-8//TRANSLIT//IGNORE",
        ];
        let mut string = Vec::new();
        for length in 0..=4u32 {
            for mut n in 0..BYTES.len().pow(length) {
                string.clear();
                for _ in 0..length {
                    string.push(BYTES[n % BYTES.len()]);
                    n /= BYTES.len();
                }
                for to in targets {
                    assert_eq!(
                        convert(&Utf8Iconv, "UTF-8", to, &string),
                        convert(&BasicIconv, "UTF-8", to, &string),
                        "{to} {string:x?}"
                    );
                }
            }
        }
    }
}
