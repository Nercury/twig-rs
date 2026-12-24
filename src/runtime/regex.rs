//! The regex engine behind the `matches` operator.
//!
//! An environment holds one ([`EnvironmentOptions::regex_engine`](super::EnvironmentOptions::regex_engine)):
//! [`RustRegex`], the syntax of the `regex` crate, by default, or with the `true-twig` feature `PcreRegex`, the PCRE2
//! of PHP. The parser asks it to check constant patterns, the operator to match.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, PoisonError, RwLock};

use crate::value::builtins::string::split_regex;
use crate::value::stack;
use regex::bytes::{Regex, RegexBuilder};

/// What compiles and runs the patterns of `matches`: PHP's `preg_match()` without captures.
///
/// A pattern is what the template wrote, delimiters and modifiers included (`/^a+$/i`);
/// [`split_regex`] takes it apart. Environments share their engine between threads.
pub trait RegexEngine: fmt::Debug + Send + Sync {
    /// Checks a constant pattern while its template is parsed (Twig: `MatchesBinary::__construct()`).
    ///
    /// # Errors
    ///
    /// What is wrong with the pattern, without a final period: `Regexp "%s" passed to "matches" is not valid: %s.` is
    /// the `SyntaxError` the template fails with.
    fn check(&self, regexp: &[u8]) -> Result<(), String>;

    /// Whether the pattern matches somewhere in `subject` (Twig: `CoreExtension::matches()`).
    ///
    /// # Errors
    ///
    /// See [`RegexError`].
    fn is_match(&self, regexp: &[u8], subject: &[u8]) -> Result<bool, RegexError>;
}

/// Why [`RegexEngine::is_match`] has no answer. The texts have no final period.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegexError {
    /// The pattern is wrong: the `RuntimeError` is `Regexp "%s" passed to "matches" is not valid: %s`.
    Invalid(String),
    /// The pattern is right, but could not be run on this subject: the `RuntimeError` is
    /// `Regexp "%s" passed to "matches" failed: %s.`.
    Failed(String),
}

impl fmt::Display for RegexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RegexError::Invalid(text) => write!(f, "invalid regexp: {text}"),
            RegexError::Failed(text) => write!(f, "match failed: {text}"),
        }
    }
}

impl std::error::Error for RegexError {}

/// `preg_last_error_msg()` for a subject that is not UTF-8 under the `u` modifier.
pub(crate) const BAD_UTF8: &str = "Malformed UTF-8 characters, possibly incorrectly encoded";

/// The default engine: the [syntax of the `regex` crate](https://docs.rs/regex/1/regex/#syntax) between PHP's
/// delimiters, matched in time linear in the subject whatever the pattern.
///
/// The modifiers mean what they mean in PHP:
///
/// | modifier | effect |
/// |---|---|
/// | `i`, `m`, `s`, `x` | the crate's flags of the same letters |
/// | `U` | quantifiers are lazy, and greedy with a `?` after them |
/// | `A` | the match has to start at the start of the subject |
/// | `u` | the pattern and the subject are UTF-8: `.` is a character, `\w`, `\d`, `\b` and `i` know Unicode. Without it they are about bytes and ASCII, and a class such as `[é]` or `\p{L}` is refused |
/// | `D`, `S`, `X`, `n`, `J` | accepted and without effect: `$` is the end of the subject only, and the others change nothing this engine's answer depends on |
/// | `r` | refused |
///
/// What a pattern written for PHP has to change is on the guide's [porting
/// page](crate::guide::porting_templates#regular-expressions).
///
/// Compiled patterns are kept, up to [`RustRegex::CACHE_SIZE`] of them.
#[derive(Default)]
pub struct RustRegex {
    cache: RwLock<Cache>,
}

#[derive(Default)]
struct Cache {
    patterns: HashMap<Box<[u8]>, Arc<Compiled>, foldhash::fast::RandomState>,
    /// The sum of the patterns' [`Compiled::weight`].
    weight: usize,
}

impl fmt::Debug for RustRegex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RustRegex").finish_non_exhaustive()
    }
}

/// A pattern ready to run.
struct Compiled {
    regex: Regex,
    /// The `u` modifier: the subject has to be UTF-8.
    utf8: bool,
    /// The `A` modifier.
    anchored: bool,
    /// What it counts in the cache: 1 up to [`SMALL_PATTERN`] of compiled size, else [`LARGE_WEIGHT`].
    weight: usize,
}

/// The compiled size up to which a pattern counts once in the cache.
const SMALL_PATTERN: usize = 1024 * 1024;

/// How often a larger pattern counts: its size is at most this many times [`SMALL_PATTERN`], the crate's default limit.
const LARGE_WEIGHT: usize = 10;

/// How deep a pattern can nest: every group, repetition, alternation and class inside of another counts. The crate
/// compiles a pattern recursively and would allow 250 levels.
const NEST_LIMIT: u32 = if stack::GROWS { 64 } else { 20 };

/// The stack a pattern is compiled with. 64 levels took up to 940 KiB in a debug build (x86-64).
const COMPILE_STACK: usize = 1024 * 1024;

/// The stack that must be left to compile `regexp` where the stack cannot grow. 20 levels took up to 366 KiB in a debug
/// build and 50 KiB in a release build (x86-64, 24 ways to nest); no pattern nests deeper than it has characters that
/// open a level.
fn stack_needed(regexp: &[u8]) -> usize {
    let (base, level) = if cfg!(debug_assertions) {
        (96 * 1024, 16 * 1024)
    } else {
        (32 * 1024, 4 * 1024)
    };
    let levels = regexp.iter().filter(|b| b"([{*+?|".contains(b)).count();
    base + levels.min(NEST_LIMIT as usize) * level
}

impl RustRegex {
    /// How many compiled patterns an engine keeps; one of more than 1 MiB counts as ten. It starts over when it has
    /// that many: templates have few constant patterns, and patterns made of data must not fill the memory.
    pub const CACHE_SIZE: usize = 256;

    /// An engine with an empty cache.
    pub fn new() -> Self {
        Self::default()
    }

    fn compiled(&self, regexp: &[u8]) -> Result<Arc<Compiled>, String> {
        let cached = self
            .cache
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .patterns
            .get(regexp)
            .map(Arc::clone);
        if let Some(compiled) = cached {
            return Ok(compiled);
        }
        if !stack::has(stack_needed(regexp)) {
            return Err(stack::StackLimit::REASON.to_owned());
        }
        let compiled = Arc::new(stack::ensure_stack(COMPILE_STACK, || compile(regexp))?);
        let mut cache = self.cache.write().unwrap_or_else(PoisonError::into_inner);
        if cache.weight + compiled.weight > Self::CACHE_SIZE {
            *cache = Cache::default();
        }
        let replaced = cache.patterns.insert(regexp.into(), Arc::clone(&compiled));
        // (another thread may have compiled the same pattern meanwhile)
        if replaced.is_none() {
            cache.weight += compiled.weight;
        }
        Ok(compiled)
    }
}

impl RegexEngine for RustRegex {
    fn check(&self, regexp: &[u8]) -> Result<(), String> {
        self.compiled(regexp).map(|_| ())
    }

    fn is_match(&self, regexp: &[u8], subject: &[u8]) -> Result<bool, RegexError> {
        let compiled = self.compiled(regexp).map_err(|reason| {
            if reason == stack::StackLimit::REASON {
                RegexError::Failed(reason)
            } else {
                RegexError::Invalid(reason)
            }
        })?;
        if compiled.utf8 && std::str::from_utf8(subject).is_err() {
            return Err(RegexError::Failed(BAD_UTF8.to_owned()));
        }
        Ok(if compiled.anchored {
            // the leftmost match starts at 0 if any does
            compiled.regex.find(subject).is_some_and(|m| m.start() == 0)
        } else {
            compiled.regex.is_match(subject)
        })
    }
}

fn compile(regexp: &[u8]) -> Result<Compiled, String> {
    let parts =
        split_regex(regexp).map_err(|warning| String::from_utf8_lossy(&warning).into_owned())?;
    if parts.has(b'r') {
        return Err("The modifier 'r' is not supported by twig-rs".to_owned());
    }
    let pattern = std::str::from_utf8(parts.pattern).map_err(|error| {
        format!(
            "Compilation failed: the pattern is not UTF-8 at offset {}",
            error.valid_up_to()
        )
    })?;
    let utf8 = parts.has(b'u');
    let mut builder = RegexBuilder::new(pattern);
    builder
        .unicode(utf8)
        .case_insensitive(parts.has(b'i'))
        .multi_line(parts.has(b'm'))
        .dot_matches_new_line(parts.has(b's'))
        .ignore_whitespace(parts.has(b'x'))
        .swap_greed(parts.has(b'U'))
        .nest_limit(NEST_LIMIT);
    let (regex, weight) = match builder.size_limit(SMALL_PATTERN).build() {
        Err(regex::Error::CompiledTooBig(_)) => (
            builder.size_limit(LARGE_WEIGHT * SMALL_PATTERN).build(),
            LARGE_WEIGHT,
        ),
        result => (result, 1),
    };
    let regex = regex.map_err(|error| match error {
        regex::Error::CompiledTooBig(limit) => {
            format!("Compilation failed: the compiled pattern is larger than {limit} bytes")
        }
        error => syntax_error(pattern, utf8, parts.has(b'x'))
            .unwrap_or_else(|| format!("Compilation failed: {error}")),
    })?;
    Ok(Compiled {
        regex,
        utf8,
        anchored: parts.has(b'A'),
        weight,
    })
}

/// The error of a pattern that does not parse in the form of PHP's, `Compilation failed: %s at offset %d`: the `regex`
/// crate only has a picture of several lines.
fn syntax_error(pattern: &str, unicode: bool, ignore_whitespace: bool) -> Option<String> {
    let error = regex_syntax::ParserBuilder::new()
        .utf8(false)
        .unicode(unicode)
        .ignore_whitespace(ignore_whitespace)
        .nest_limit(NEST_LIMIT)
        .build()
        .parse(pattern)
        .err()?;
    let (kind, span) = match &error {
        regex_syntax::Error::Parse(error) => (error.kind().to_string(), error.span()),
        regex_syntax::Error::Translate(error) => (error.kind().to_string(), error.span()),
        _ => return None,
    };
    Some(format!(
        "Compilation failed: {kind} at offset {}",
        span.start.offset
    ))
}

/// PCRE2 10.44 as PHP bundles it, with PHP's `preg_match()` semantics, limits and messages: every
/// pattern a template for PHP has works unchanged. It is there with the `true-twig` feature, which needs a C
/// compiler, and an environment uses it when it is told to
/// ([`EnvironmentOptions::true_twig()`](super::EnvironmentOptions::true_twig)).
#[cfg(feature = "true-twig")]
#[derive(Debug, Clone, Copy, Default)]
pub struct PcreRegex;

#[cfg(feature = "true-twig")]
impl RegexEngine for PcreRegex {
    /// `preg_match($regexp, '')` with an error handler that stops at the first warning.
    fn check(&self, regexp: &[u8]) -> Result<(), String> {
        if !stack::has(crate::pcre::stack_needed(regexp)) {
            return Err(stack::StackLimit::REASON.to_owned());
        }
        let mut first: Option<crate::pcre::Diagnostic> = None;
        crate::pcre::with_thread_state(|pcre| {
            pcre.preg_match(regexp, b"", &mut |diagnostic| {
                first.get_or_insert(diagnostic);
            });
        });
        match first {
            Some(diagnostic) => Err(String::from_utf8_lossy(&diagnostic.message).into_owned()),
            None => Ok(()),
        }
    }

    fn is_match(&self, regexp: &[u8], subject: &[u8]) -> Result<bool, RegexError> {
        use crate::pcre::MatchesError;
        if !stack::has(crate::pcre::stack_needed(regexp)) {
            return Err(RegexError::Failed(stack::StackLimit::REASON.to_owned()));
        }
        match crate::pcre::matches(regexp, subject) {
            Ok(result) => Ok(result != 0),
            Err(MatchesError::Invalid(diagnostic)) => Err(RegexError::Invalid(
                String::from_utf8_lossy(&diagnostic.message).into_owned(),
            )),
            Err(MatchesError::Failed(error)) => Err(RegexError::Failed(error.message().to_owned())),
        }
    }
}
