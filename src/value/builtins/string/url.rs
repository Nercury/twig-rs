//! `rawurlencode()`, `urlencode()` and `http_build_query()` (reference/php/stdlib.md §5.9): Twig's
//! `url_encode` filter (`http_build_query($array, '', '&', PHP_QUERY_RFC3986)` for arrays,
//! `rawurlencode()` otherwise) and the `url` escaping strategy.

use super::{long_param, str_param};
use crate::value::convert;
use crate::value::diag::Diagnostics;
use crate::value::error::{PhpError, PhpResult};
use crate::value::key::ArrayKey;
use crate::value::object::ObjectRef;
use crate::value::param::{self, Arg};
use crate::value::string::PhpString;
use crate::value::types;
use crate::value::value::Value;

/// `PHP_QUERY_RFC1738`: spaces as `+`, `~` encoded (`urlencode()`).
pub const PHP_QUERY_RFC1738: i64 = 1;
/// `PHP_QUERY_RFC3986`: spaces as `%20`, `~` kept (`rawurlencode()`).
pub const PHP_QUERY_RFC3986: i64 = 2;

const HEXCHARS: &[u8; 16] = b"0123456789ABCDEF";

/// Port of `php_url_encode_impl()` (PHPSRC/ext/standard/url.c), appending to `out`: bytes
/// `A-Z a-z 0-9 - _ .` (and `~` when `raw`) are kept, a space becomes `+` unless `raw`, every other
/// byte becomes `%XX` with uppercase hex digits.
pub fn url_encode_into(out: &mut Vec<u8>, s: &[u8], raw: bool) {
    out.reserve(s.len());
    for &c in s {
        if !raw && c == b' ' {
            out.push(b'+');
        } else if c.is_ascii_alphanumeric()
            || c == b'-'
            || c == b'.'
            || c == b'_'
            || (raw && c == b'~')
        {
            out.push(c);
        } else {
            out.extend_from_slice(&[
                b'%',
                HEXCHARS[usize::from(c >> 4)],
                HEXCHARS[usize::from(c & 15)],
            ]);
        }
    }
}

/// `php_raw_url_encode()` (`raw = true`) / `php_url_encode()` (`raw = false`).
pub fn url_encode_bytes(s: &[u8], raw: bool) -> PhpString {
    // [`url_encode_into`], sized first so that the string is built in one allocation
    let unreserved = |c: u8| {
        c.is_ascii_alphanumeric() || c == b'-' || c == b'.' || c == b'_' || (raw && c == b'~')
    };
    let len = s
        .iter()
        .map(|&c| {
            if unreserved(c) || (!raw && c == b' ') {
                1
            } else {
                3
            }
        })
        .sum();
    PhpString::build(len, |buf| {
        let mut at = 0;
        for &c in s {
            if !raw && c == b' ' {
                buf[at] = b'+';
                at += 1;
            } else if unreserved(c) {
                buf[at] = c;
                at += 1;
            } else {
                buf[at] = b'%';
                buf[at + 1] = HEXCHARS[usize::from(c >> 4)];
                buf[at + 2] = HEXCHARS[usize::from(c & 15)];
                at += 3;
            }
        }
    })
}

/// Port of `PHP_FUNCTION(rawurlencode)` (RFC 3986).
pub fn rawurlencode(string: &Value, diag: &mut dyn Diagnostics) -> PhpResult<PhpString> {
    let s = str_param(string, "rawurlencode", 1, "string", diag)?;
    Ok(url_encode_bytes(&s, true))
}

/// Port of `PHP_FUNCTION(urlencode)` (`application/x-www-form-urlencoded`).
pub fn urlencode(string: &Value, diag: &mut dyn Diagnostics) -> PhpResult<PhpString> {
    let s = str_param(string, "urlencode", 1, "string", diag)?;
    Ok(url_encode_bytes(&s, false))
}

/// The deepest nesting of arrays and objects `http_build_query()` walks: PHP checks its C stack at
/// every table (`php_url_encode_hash_ex()`) and throws `Maximum call stack size reached.` when it runs
/// low, which on the oracle (8 MiB stack) happens for tables nested 30,573 deep (`a|url_encode` at
/// the top level of a template).
pub const MAX_QUERY_DEPTH: usize = 30_572;

/// The state of one `http_build_query()` run (`smart_str formstr` plus the recursion guard).
struct QueryBuilder<'a> {
    out: Vec<u8>,
    /// `formstr->s != NULL`: something was appended, so the next pair needs a separator.
    started: bool,
    arg_sep: &'a [u8],
    raw: bool,
    /// Objects whose property tables are being walked (`GC_PROTECT_RECURSION`).
    visiting: Vec<ObjectRef>,
    /// The key prefixes of the tables being walked, each one extending the one before it (PHP builds
    /// a new string per table): a table's prefix is `prefix[..len]` for the length it is given.
    prefix: Vec<u8>,
    /// The tables being walked (see [`MAX_QUERY_DEPTH`]).
    depth: usize,
}

/// A key of the table being encoded: an integer index or a (property) name.
enum QueryKey<'k> {
    Index(i64),
    Name(&'k [u8]),
}

impl QueryBuilder<'_> {
    /// Port of `php_url_encode_scalar()` (PHPSRC/ext/standard/http.c).
    fn scalar(
        &mut self,
        value: &Value,
        key: &QueryKey<'_>,
        num_prefix: &[u8],
        key_prefix: Option<usize>,
        diag: &mut dyn Diagnostics,
    ) -> PhpResult<()> {
        if self.started {
            self.out.extend_from_slice(self.arg_sep);
        }
        self.started = true;
        if let Some(len) = key_prefix {
            self.out.extend_from_slice(&self.prefix[..len]);
        }
        match key {
            QueryKey::Name(name) => url_encode_into(&mut self.out, name, self.raw),
            QueryKey::Index(idx) => {
                self.out.extend_from_slice(num_prefix);
                self.out.extend_from_slice(idx.to_string().as_bytes());
            }
        }
        if key_prefix.is_some() {
            self.out.extend_from_slice(b"%5D");
        }
        self.out.push(b'=');
        let mut value = value.clone();
        loop {
            match &value {
                Value::String(s) => url_encode_into(&mut self.out, s, self.raw),
                Value::Int(i) => self.out.extend_from_slice(i.to_string().as_bytes()),
                Value::Float(d) => {
                    let s = convert::double_to_string(*d, diag)?;
                    url_encode_into(&mut self.out, &s, self.raw);
                }
                Value::Bool(false) => self.out.push(b'0'),
                Value::Bool(true) => self.out.push(b'1'),
                Value::Object(o) => match o.enum_case_value() {
                    Some(backing) => {
                        value = backing.clone();
                        continue;
                    }
                    None => {
                        return Err(PhpError::value_error(format!(
                            "Unbacked enum {} cannot be converted to a string",
                            o.class().display_name()
                        )));
                    }
                },
                Value::Null | Value::Array(_) => unreachable!("handled by the caller"),
            }
            // every pair repeats the prefix of its table, so the output of nested tables grows with the square of
            // their depth: PHP stops at its memory limit
            return crate::value::builtins::format::check_alloc(self.out.len());
        }
    }

    /// Port of `php_url_encode_hash_ex()` (PHPSRC/ext/standard/http.c) for one table: an array's
    /// elements or the properties of `object` visible from Twig's scope. `key_prefix` is the length of
    /// the table's prefix in [`QueryBuilder::prefix`].
    fn table(
        &mut self,
        container: &Value,
        num_prefix: &[u8],
        key_prefix: Option<usize>,
        diag: &mut dyn Diagnostics,
    ) -> PhpResult<()> {
        if let Value::Object(o) = container
            && self.visiting.iter().any(|v| ObjectRef::ptr_eq(v, o))
        {
            return Ok(());
        }
        // Very deeply structured data could trigger a stack overflow, even without recursion.
        if self.depth >= MAX_QUERY_DEPTH {
            return Err(PhpError::error("Maximum call stack size reached."));
        }
        self.depth += 1;
        let result = crate::value::stack::ensure_sufficient_stack(|| {
            self.table_in_place(container, num_prefix, key_prefix, diag)
        });
        self.depth -= 1;
        result
    }

    fn table_in_place(
        &mut self,
        container: &Value,
        num_prefix: &[u8],
        key_prefix: Option<usize>,
        diag: &mut dyn Diagnostics,
    ) -> PhpResult<()> {
        let entries: Vec<(ArrayKey, Value)> = match container {
            Value::Array(a) => a.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            Value::Object(o) => o
                .visible_properties(diag)?
                .into_iter()
                .map(|(name, v)| (ArrayKey::Str(name), v))
                .collect(),
            _ => unreachable!("tables are arrays or objects"),
        };
        let guard = matches!(container, Value::Object(_));
        if let Value::Object(o) = container {
            self.visiting.push(o.clone());
        }
        let result = self.entries(&entries, num_prefix, key_prefix, diag);
        if guard {
            self.visiting.pop();
        }
        result
    }

    fn entries(
        &mut self,
        entries: &[(ArrayKey, Value)],
        num_prefix: &[u8],
        key_prefix: Option<usize>,
        diag: &mut dyn Diagnostics,
    ) -> PhpResult<()> {
        for (key, value) in entries {
            let key = match key {
                ArrayKey::Int(i) => QueryKey::Index(*i),
                ArrayKey::Str(s) => QueryKey::Name(s),
            };
            let nested = match value {
                Value::Array(_) => true,
                Value::Object(o) => o.enum_case_name().is_none(),
                _ => false,
            };
            if nested {
                // the new prefix extends this table's (`key_prefix` then the key)
                self.prefix.truncate(key_prefix.unwrap_or(0));
                match &key {
                    QueryKey::Name(name) => url_encode_into(&mut self.prefix, name, self.raw),
                    QueryKey::Index(idx) => {
                        if key_prefix.is_none() {
                            self.prefix.extend_from_slice(num_prefix);
                        }
                        self.prefix.extend_from_slice(idx.to_string().as_bytes());
                    }
                }
                self.prefix.extend_from_slice(if key_prefix.is_some() {
                    b"%5D%5B"
                } else {
                    b"%5B"
                });
                let len = self.prefix.len();
                self.table(value, b"", Some(len), diag)?;
            } else if value.is_null() {
                continue;
            } else {
                self.scalar(value, &key, num_prefix, key_prefix, diag)?;
            }
        }
        Ok(())
    }
}

/// The body of `PHP_FUNCTION(http_build_query)` (PHPSRC/ext/standard/http.c) on parsed arguments.
///
/// Walks `data` (an array, or an object's properties visible from outside its class) in order:
/// `null` values are skipped, nested arrays and non-enum objects recurse with `key%5B...%5D`
/// prefixes (an object already being walked is skipped), `true`/`false` become `1`/`0`, ints are
/// decimal, floats use PHP string conversion (precision 14), backed enums contribute their value
/// and unbacked ones throw `ValueError: Unbacked enum X cannot be converted to a string`. Integer
/// keys of the outermost table get `numeric_prefix`; `arg_separator` `None` means `&`
/// (`arg_separator.output`); keys and values are encoded with `rawurlencode()` when
/// `encoding_type` is [`PHP_QUERY_RFC3986`] (compared after truncation to a C `int`) and with
/// `urlencode()` otherwise.
///
/// An output growing past 128 MiB (nested tables repeat their prefix in every pair) fails with
/// PHP's `Allowed memory size of 134217728 bytes exhausted (tried to allocate N bytes)`, N being
/// the size of the string holding the output written so far; PHP stops at its `memory_limit`.
pub fn build_query(
    data: &Value,
    numeric_prefix: &[u8],
    arg_separator: Option<&[u8]>,
    encoding_type: i64,
    diag: &mut dyn Diagnostics,
) -> PhpResult<PhpString> {
    let mut builder = QueryBuilder {
        out: Vec::new(),
        started: false,
        arg_sep: arg_separator.unwrap_or(b"&"),
        raw: encoding_type as i32 == PHP_QUERY_RFC3986 as i32,
        visiting: Vec::new(),
        prefix: Vec::new(),
        depth: 0,
    };
    builder.table(data, numeric_prefix, None, diag)?;
    Ok(PhpString::from(builder.out))
}

/// Port of `PHP_FUNCTION(http_build_query)` (`http_build_query(array|object $data, string
/// $numeric_prefix = "", ?string $arg_separator = null, int $encoding_type = PHP_QUERY_RFC1738):
/// string`); see [`build_query`].
///
/// `data` must be an array or an object (`TypeError: http_build_query(): Argument #1 ($data) must
/// be of type array, X given`) but not an enum (`... must not be an enum, X given`).
pub fn http_build_query(
    data: &Value,
    numeric_prefix: Option<&Value>,
    arg_separator: Option<&Value>,
    encoding_type: Option<&Value>,
    diag: &mut dyn Diagnostics,
) -> PhpResult<PhpString> {
    const F: &str = "http_build_query";
    if !matches!(data, Value::Array(_) | Value::Object(_)) {
        return Err(Arg::new(F, 1, "data").type_error("of type array", data));
    }
    let prefix = match numeric_prefix {
        Some(p) => str_param(p, F, 2, "numeric_prefix", diag)?,
        None => PhpString::empty(),
    };
    let sep = match arg_separator {
        Some(s) => param::parse_str_or_null(
            s,
            &Arg::new(F, 3, "arg_separator").declared("?string"),
            diag,
        )?,
        None => None,
    };
    let enc_type = match encoding_type {
        Some(e) => long_param(e, F, 4, "encoding_type", diag)?,
        None => PHP_QUERY_RFC1738,
    };
    if let Value::Object(o) = data
        && o.enum_case_name().is_some()
    {
        return Err(PhpError::type_error(format!(
            "{F}(): Argument #1 ($data) must not be an enum, {} given",
            types::zend_zval_value_name(data)
        )));
    }
    build_query(data, &prefix, sep.as_deref(), enc_type, diag)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deep_tables_build_up_to_where_php_does() {
        std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(|| {
                // tables nested `n + 1` deep, with a scalar in the innermost one
                let nested = |n: usize| {
                    let mut value =
                        Value::Array(crate::value::array::Array::from_values([Value::Int(1)]));
                    for _ in 0..n {
                        value = Value::Array(crate::value::array::Array::from_values([value]));
                    }
                    value
                };
                let mut d = Vec::new();
                let query = build_query(
                    &nested(MAX_QUERY_DEPTH - 1),
                    b"",
                    None,
                    PHP_QUERY_RFC3986,
                    &mut d,
                )
                .unwrap();
                // `0%5B0%5D%5B...0%5D=1`: the key prefix of each table extends its parent's
                assert_eq!(query.len(), 7 * (MAX_QUERY_DEPTH - 1) + 3);
                assert!(query.as_bytes().starts_with(b"0%5B0%5D%5B0%5D%5B"));
                assert!(query.as_bytes().ends_with(b"%5B0%5D=1"));
                let error = build_query(
                    &nested(MAX_QUERY_DEPTH),
                    b"",
                    None,
                    PHP_QUERY_RFC3986,
                    &mut d,
                )
                .unwrap_err();
                assert_eq!(error.message(), "Maximum call stack size reached.");
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// `[1, [1, [...]]]`: every pair repeats the prefix of its table, so the output grows with the square of the
    /// depth; past 128 MiB it fails as PHP does at its memory limit (PHP with 128M, which also holds the copies of
    /// its buffers, already fails at 4,000 levels: 56 MB of output).
    #[test]
    fn quadratic_output_stops_at_the_memory_limit() {
        let nested = |n: usize| {
            let mut value = Value::Array(crate::value::array::Array::new());
            for _ in 0..n {
                value = Value::Array(crate::value::array::Array::from_values([
                    Value::Int(1),
                    value,
                ]));
            }
            value
        };
        let mut d = Vec::new();
        let query = build_query(&nested(3_000), b"", None, PHP_QUERY_RFC1738, &mut d).unwrap();
        assert_eq!(query.len(), 31_501_499);
        let error = build_query(&nested(7_000), b"", None, PHP_QUERY_RFC1738, &mut d).unwrap_err();
        assert!(
            error.to_string().starts_with(
                "Error: Allowed memory size of 134217728 bytes exhausted (tried to allocate "
            ),
            "{error}"
        );
    }

    #[test]
    fn encoded_strings_match_the_appending_encoder() {
        let all: Vec<u8> = (0..=255).collect();
        for raw in [true, false] {
            for s in [&all[..], b"", b"a b~c-d.e_f", b"%%  "] {
                let mut expected = Vec::new();
                url_encode_into(&mut expected, s, raw);
                assert_eq!(url_encode_bytes(s, raw).as_bytes(), &expected[..]);
            }
        }
    }
}
