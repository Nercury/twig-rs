//! The front end of PHP's `preg_*()` functions: a regex is `/pattern/modifiers`, and what is wrong with the
//! delimiters or the modifiers is a warning of PHP's, whatever engine compiles the pattern.

/// A regex taken apart by [`split_regex`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DelimitedRegex<'a> {
    /// What is between the delimiters, with its backslashes (`\/` stays `\/`).
    pub pattern: &'a [u8],
    /// What follows the end delimiter: any of `imnsxADrSXUuJ`, spaces and line ends, each of them known to PHP.
    pub modifiers: &'a [u8],
}

impl DelimitedRegex<'_> {
    /// Whether the regex has the modifier.
    pub fn has(&self, modifier: u8) -> bool {
        self.modifiers.contains(&modifier)
    }
}

/// Takes a regex apart into its pattern and its modifiers.
///
/// Port of the first half of `pcre_get_compiled_regex_cache_ex()` (PHPSRC/ext/pcre/php_pcre.c): leading whitespace is
/// skipped, a bracket is closed by its counterpart (nested pairs are counted), a backslash hides the byte after it.
///
/// # Errors
///
/// The text of PHP's warning without the `preg_match(): ` in front: `Empty regular expression`, `Delimiter must not be
/// alphanumeric, backslash, or NUL byte`, `No ending delimiter '%c' found`, `No ending matching delimiter '%c' found`,
/// `Unknown modifier '%c'` and `NUL byte is not a valid modifier`. It holds the byte in question as it is, so it need
/// not be UTF-8.
///
/// ```
/// use twig::value::builtins::string::split_regex;
///
/// let regex = split_regex(b"{^[a-z]{2}$}iu").unwrap();
/// assert_eq!(regex.pattern, b"^[a-z]{2}$");
/// assert!(regex.has(b'i') && regex.has(b'u') && !regex.has(b'x'));
/// assert_eq!(split_regex(b"/a").unwrap_err(), b"No ending delimiter '/' found");
/// ```
pub fn split_regex(regex: &[u8]) -> Result<DelimitedRegex<'_>, Vec<u8>> {
    let end = regex.len();
    // `isspace()` of the C and C.UTF-8 locales: ASCII whitespace only
    let Some(start) = regex
        .iter()
        .position(|c| !matches!(c, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r'))
    else {
        return Err(b"Empty regular expression".to_vec());
    };
    let start_delimiter = regex[start];
    if start_delimiter.is_ascii_alphanumeric() || matches!(start_delimiter, b'\\' | 0) {
        return Err(b"Delimiter must not be alphanumeric, backslash, or NUL byte".to_vec());
    }
    let end_delimiter = match start_delimiter {
        b'(' => b')',
        b'[' => b']',
        b'{' => b'}',
        b'<' => b'>',
        other => other,
    };

    let p = start + 1;
    let mut pp = p;
    // With one delimiter for both ends the first one found is the end; a bracket ends at depth 0.
    let mut brackets = 1i32;
    while pp < end {
        let c = regex[pp];
        if c == b'\\' && pp + 1 < end {
            pp += 1;
        } else if c == end_delimiter {
            brackets -= 1;
            if brackets <= 0 {
                break;
            }
        } else if c == start_delimiter {
            brackets += 1;
        }
        pp += 1;
    }
    if pp >= end {
        let mut message = if start_delimiter == end_delimiter {
            b"No ending delimiter '".to_vec()
        } else {
            b"No ending matching delimiter '".to_vec()
        };
        message.push(end_delimiter);
        message.extend_from_slice(b"' found");
        return Err(message);
    }

    let modifiers = &regex[pp + 1..];
    for &c in modifiers {
        match c {
            b'i' | b'm' | b'n' | b's' | b'x' | b'A' | b'D' | b'r' | b'S' | b'X' | b'U' | b'u'
            | b'J' | b' ' | b'\n' | b'\r' => {}
            0 => return Err(b"NUL byte is not a valid modifier".to_vec()),
            // 'e' (legacy eval) and everything else
            _ => {
                let mut message = b"Unknown modifier '".to_vec();
                message.push(c);
                message.push(b'\'');
                return Err(message);
            }
        }
    }
    Ok(DelimitedRegex {
        pattern: &regex[p..pp],
        modifiers,
    })
}
