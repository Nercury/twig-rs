//! Twig's error model: `Twig\Error\Error` and its `SyntaxError`, `LoaderError` and `RuntimeError` subclasses
//! (TWIG/src/Error/), the sandbox's `Twig\Sandbox\SecurityError` family (TWIG/src/Sandbox/), and the PHP throwables
//! that are not Twig errors (`LogicException`, and `ErrorException`, `ValueError`, `TypeError`, ... carried as
//! [`ErrorKind::Php`]).
//!
//! Twig treats the two groups differently: a Twig error keeps its class when it crosses a template and gets the
//! template's name and line (`Error::updateRepr()`), while any other throwable raised inside a template is wrapped by
//! the template that handles it (`Template::handleException()`: `An exception has been thrown during the rendering
//! of a template ("%s").`) and by `Environment::compileSource()` while compiling. [`ErrorKind::is_twig_error`] tells
//! them apart.
//!
//! Messages are Rust strings. Where Twig would interpolate template bytes that are not valid UTF-8 into a message,
//! twig-rs uses a lossy conversion (invalid sequences become U+FFFD); this is the only intended difference from
//! the PHP messages.

use std::any::Any;
use std::fmt::{self, Write as _};
use std::sync::Arc;

use crate::value::{PhpError, ThrowableClass};

use crate::source::Source;

/// Result alias for operations that fail with a Twig [`Error`].
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// The PHP exception class an [`Error`] stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    /// `Twig\Error\SyntaxError`: lexer, parser and compile-time errors.
    Syntax,
    /// `Twig\Error\LoaderError`: template loading errors.
    Loader,
    /// `Twig\Error\RuntimeError`: errors raised while rendering.
    Runtime,
    /// `Twig\Sandbox\SecurityError`: a sandbox violation of its own class (raised by a custom security policy).
    Security,
    /// `Twig\Sandbox\SecurityNotAllowedTagError`: a tag the security policy does not allow.
    SecurityNotAllowedTag,
    /// `Twig\Sandbox\SecurityNotAllowedFilterError`: a filter the security policy does not allow.
    SecurityNotAllowedFilter,
    /// `Twig\Sandbox\SecurityNotAllowedFunctionError`: a function the security policy does not allow.
    SecurityNotAllowedFunction,
    /// `Twig\Sandbox\SecurityNotAllowedTestError`: a test the security policy does not allow.
    SecurityNotAllowedTest,
    /// `Twig\Sandbox\SecurityNotAllowedMethodError`: a method call the security policy does not allow.
    SecurityNotAllowedMethod,
    /// `Twig\Sandbox\SecurityNotAllowedPropertyError`: a property read the security policy does not allow.
    SecurityNotAllowedProperty,
    /// PHP's `LogicException`: a programming error Twig reports outside its own error classes (registering an
    /// extension too late, a node built without a required child, ...). Such errors carry no template location.
    Logic,
    /// Any other PHP throwable that is not a Twig error: an `ErrorException` made from a PHP warning or notice, a
    /// `ValueError`, a `TypeError`, an exception of a host object, ... The throwable itself (its class and verbatim
    /// message) is [`Error::php_error`], its class [`Error::class_name`]; such errors carry no template location.
    Php,
}

impl ErrorKind {
    /// The fully qualified PHP class name, e.g. `Twig\Error\SyntaxError` (what Twig's test harness prints). For
    /// [`ErrorKind::Php`], which stands for many classes, this is the interface they share, `Throwable`;
    /// [`Error::class_name`] gives the class of a particular error.
    pub fn class_name(self) -> &'static str {
        match self {
            ErrorKind::Syntax => "Twig\\Error\\SyntaxError",
            ErrorKind::Loader => "Twig\\Error\\LoaderError",
            ErrorKind::Runtime => "Twig\\Error\\RuntimeError",
            ErrorKind::Security => "Twig\\Sandbox\\SecurityError",
            ErrorKind::SecurityNotAllowedTag => "Twig\\Sandbox\\SecurityNotAllowedTagError",
            ErrorKind::SecurityNotAllowedFilter => "Twig\\Sandbox\\SecurityNotAllowedFilterError",
            ErrorKind::SecurityNotAllowedFunction => {
                "Twig\\Sandbox\\SecurityNotAllowedFunctionError"
            }
            ErrorKind::SecurityNotAllowedTest => "Twig\\Sandbox\\SecurityNotAllowedTestError",
            ErrorKind::SecurityNotAllowedMethod => "Twig\\Sandbox\\SecurityNotAllowedMethodError",
            ErrorKind::SecurityNotAllowedProperty => {
                "Twig\\Sandbox\\SecurityNotAllowedPropertyError"
            }
            ErrorKind::Logic => "LogicException",
            ErrorKind::Php => "Throwable",
        }
    }

    /// Whether the class extends `Twig\Error\Error` (syntax, loader, runtime and sandbox errors): such errors get the
    /// template's name and line in their message and are not wrapped by templates or by the compilation.
    pub fn is_twig_error(self) -> bool {
        !matches!(self, ErrorKind::Logic | ErrorKind::Php)
    }

    /// Whether the class extends `Twig\Sandbox\SecurityError`.
    pub fn is_security_error(self) -> bool {
        matches!(
            self,
            ErrorKind::Security
                | ErrorKind::SecurityNotAllowedTag
                | ErrorKind::SecurityNotAllowedFilter
                | ErrorKind::SecurityNotAllowedFunction
                | ErrorKind::SecurityNotAllowedTest
                | ErrorKind::SecurityNotAllowedMethod
                | ErrorKind::SecurityNotAllowedProperty
        )
    }
}

/// A Twig error: a kind, the raw message, the template line and column, the template source and an optional
/// previous error. [`Display`](fmt::Display) prints the final message exactly like Twig's `Error::getMessage()`.
///
/// Twig: `Twig\Error\Error` (TWIG/src/Error/Error.php). The template line keeps Twig's conventions: `-1` (the
/// default) means "unknown, may be guessed later" and `0` means "no line"; only lines `> 0` are printed.
///
/// An error of a kind that is not a Twig error ([`ErrorKind::Logic`], [`ErrorKind::Php`]) stands for that PHP
/// throwable: its message is the raw message, whatever line or source is set.
///
/// # Reports
///
/// `{}` prints Twig's message and nothing else (it is what Twig's `getMessage()` returns, byte for byte). `{:#}` and
/// `{:?}` print a report for people: the PHP class and the message, the template and line, the source lines around
/// the line with the line marked (and a caret under the column when it is known, see [`source_excerpt`]), then each
/// previous error. So `fn main() -> twig::Result<()>` and `unwrap()` show where a template failed. `{:#?}` lists the
/// fields of the error instead.
///
/// ```
/// use twig::{Array, Environment, EnvironmentOptions, loader::ArrayLoader};
///
/// let env = Environment::with_options(
///     ArrayLoader::new([("page.html", "<p>\n{{ 10 / count }}\n</p>")]),
///     EnvironmentOptions { strict_variables: true, ..Default::default() },
/// );
/// let error = env.render("page.html", twig::context! { count => 0 }).unwrap_err();
/// assert_eq!(
///     format!("{error:#}"),
///     "Twig\\Error\\RuntimeError: An exception has been thrown during the rendering of a template \
///      (\"Division by zero\") in \"page.html\" at line 2.
///  --> page.html:2
///   |
/// 1 | <p>
/// 2 > {{ 10 / count }}
/// 3 | </p>
/// caused by: DivisionByZeroError: Division by zero",
/// );
/// assert_eq!(format!("{error:?}"), format!("{error:#}"));
/// ```
///
/// [`source_excerpt`]: Error::source_excerpt
#[derive(Clone)]
pub struct Error {
    inner: Box<Inner>,
}

#[derive(Clone)]
struct Inner {
    kind: ErrorKind,
    raw_message: String,
    line: i64,
    column: Option<usize>,
    source: Option<Source>,
    previous: Option<Arc<dyn std::error::Error + Send + Sync + 'static>>,
    /// The PHP throwable an [`ErrorKind::Php`] (or a converted `LogicException`) error stands for.
    php: Option<PhpError>,
    /// Structured data of the exception object that its message does not show (the names a sandbox violation
    /// carries: `getTagName()`, `getClassName()`, ...).
    detail: Option<Arc<dyn Any + Send + Sync>>,
}

impl Error {
    /// An error with Twig's constructor defaults: line `-1`, no source, no column, no previous error.
    ///
    /// Twig: `new Error($message)`.
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Error {
            inner: Box::new(Inner {
                kind,
                raw_message: message.into(),
                line: -1,
                column: None,
                source: None,
                previous: None,
                php: None,
                detail: None,
            }),
        }
    }

    /// The error standing for a PHP throwable that is not a Twig error: [`ErrorKind::Logic`] for a
    /// `LogicException`, [`ErrorKind::Php`] for anything else (`ErrorException`, `ValueError`, `TypeError`, ...).
    /// The message is the throwable's (lossy UTF-8); the throwable stays available as [`php_error`](Self::php_error)
    /// and comes back unchanged when the error crosses the engine again.
    pub fn php(error: PhpError) -> Self {
        let kind = if *error.class() == ThrowableClass::LogicException {
            ErrorKind::Logic
        } else {
            ErrorKind::Php
        };
        let mut converted = Error::new(kind, error.message_lossy().into_owned());
        converted.inner.php = Some(error);
        converted
    }

    /// Attaches structured data of the exception object (see [`detail`](Self::detail)).
    #[must_use]
    pub(crate) fn with_detail(mut self, detail: Arc<dyn Any + Send + Sync>) -> Self {
        self.inner.detail = Some(detail);
        self
    }

    /// Structured data of the exception object that is not part of its message, e.g. the
    /// [`SecurityError`](crate::runtime::SecurityError) of a sandbox violation.
    pub(crate) fn detail<T: Any>(&self) -> Option<&T> {
        self.inner.detail.as_deref()?.downcast_ref::<T>()
    }

    /// The PHP throwable this error stands for: the one given to [`Error::php`], else (for a `LogicException` made
    /// with [`Error::logic`]) `None`.
    pub fn php_error(&self) -> Option<&PhpError> {
        self.inner.php.as_ref()
    }

    /// The fully qualified PHP class of the error: [`ErrorKind::class_name`], or the class of the PHP throwable an
    /// [`ErrorKind::Php`] error stands for (e.g. `ErrorException`, `ValueError`).
    pub fn class_name(&self) -> &str {
        match &self.inner.php {
            Some(php) => php.class().name(),
            None => self.inner.kind.class_name(),
        }
    }

    /// Twig: `new SyntaxError($message)`.
    pub fn syntax(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Syntax, message)
    }

    /// Twig: `new LoaderError($message)`.
    pub fn loader(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Loader, message)
    }

    /// Twig: `new RuntimeError($message)`.
    pub fn runtime(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Runtime, message)
    }

    /// PHP: `new LogicException($message)`.
    pub fn logic(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Logic, message)
    }

    /// Sets the template line (constructor argument `$lineno`).
    #[must_use]
    pub fn with_line(mut self, line: i64) -> Self {
        self.inner.line = line;
        self
    }

    /// Sets the template column (constructor argument `$columnno`).
    #[must_use]
    pub fn with_column(mut self, column: Option<usize>) -> Self {
        self.inner.column = column;
        self
    }

    /// Sets the template source (constructor argument `$source`). A Twig error asks the source for its path now,
    /// which resolves a lazily resolved path ([`Source::with_lazy_path`]), as `Error::updateRepr()` does.
    #[must_use]
    pub fn with_source(mut self, source: Source) -> Self {
        self.inner.source = Some(source);
        self.update_repr();
        self
    }

    /// Sets the previous error (constructor argument `$previous`).
    #[must_use]
    pub fn with_previous<E>(mut self, previous: E) -> Self
    where
        E: std::error::Error + Send + Sync + 'static,
    {
        self.inner.previous = Some(Arc::new(previous));
        self
    }

    /// The Twig exception class this error stands for.
    pub fn kind(&self) -> ErrorKind {
        self.inner.kind
    }

    /// The message as passed to the constructor plus appended parts. Twig: `Error::getRawMessage()`.
    pub fn raw_message(&self) -> &str {
        &self.inner.raw_message
    }

    /// Twig: `Error::getTemplateLine()`.
    pub fn template_line(&self) -> i64 {
        self.inner.line
    }

    /// Twig: `Error::setTemplateLine()`.
    pub fn set_template_line(&mut self, line: i64) {
        self.inner.line = line;
    }

    /// The 1-based template column, if known. Twig: `Error::getTemplateColumn()`.
    pub fn template_column(&self) -> Option<usize> {
        self.inner.column
    }

    /// Twig: `Error::setTemplateColumn()`.
    pub fn set_template_column(&mut self, column: Option<usize>) {
        self.inner.column = column;
    }

    /// The source of the template the error belongs to. Twig: `Error::getSourceContext()`.
    pub fn source_context(&self) -> Option<&Source> {
        self.inner.source.as_ref()
    }

    /// Twig: `Error::setSourceContext()`. A Twig error asks the source for its path now (see
    /// [`with_source`](Self::with_source)).
    pub fn set_source_context(&mut self, source: Option<Source>) {
        self.inner.source = source;
        self.update_repr();
    }

    /// The source part of `Error::updateRepr()` (TWIG/src/Error/Error.php): `if ($this->source &&
    /// $this->source->getPath())` resolves a lazily resolved path the first time the error gets the source (the
    /// source keeps the path, so the later calls of `updateRepr()` find it resolved). The message itself is built by
    /// [`message`](Self::message). Errors that are not Twig errors have no `updateRepr()`.
    fn update_repr(&self) {
        if self.inner.kind.is_twig_error()
            && let Some(source) = &self.inner.source
        {
            source.path();
        }
    }

    /// The previous error, if any. Twig: `Exception::getPrevious()`. Also available as
    /// [`std::error::Error::source`].
    pub fn previous(&self) -> Option<&(dyn std::error::Error + Send + Sync + 'static)> {
        self.inner.previous.as_deref()
    }

    /// Appends to the raw message. Twig: `Error::appendMessage()`.
    pub fn append_message(&mut self, message: &str) {
        self.inner.raw_message.push_str(message);
    }

    /// Fills in an unknown template line: when the line is `-1` (or lower), it becomes the line returned by
    /// `find_line`, or `0` (no line in the message) when that returns `None`. A known line (`> -1`) is kept and
    /// `find_line` is not called.
    ///
    /// Twig: `Error::guess()` (TWIG/src/Error/Error.php), whose `guessTemplateInfo()` sets the line to `0` and then
    /// looks for the line of the template being executed in the PHP backtrace; `find_line` stands for that search.
    pub fn guess(&mut self, find_line: impl FnOnce(&Self) -> Option<i64>) {
        if self.inner.line > -1 {
            return;
        }
        self.inner.line = 0;
        if let Some(line) = find_line(self) {
            self.inner.line = line;
        }
    }

    /// Appends `Did you mean "a", "b"?` listing the items close to `name`: items within a Levenshtein distance of
    /// `strlen(name) / 3`, or containing `name`, sorted by distance (ties keep the order of `items`). Does nothing
    /// when there is no such item.
    ///
    /// Twig: `SyntaxError::addSuggestions()` (TWIG/src/Error/SyntaxError.php).
    pub fn add_suggestions<I>(&mut self, name: &[u8], items: I)
    where
        I: IntoIterator,
        I::Item: AsRef<[u8]>,
    {
        // `$alternatives[$item] = $lev`: an ordered map, a repeated item keeps its first position.
        let mut alternatives: Vec<(Vec<u8>, usize)> = Vec::new();
        for item in items {
            let item = item.as_ref();
            let lev = levenshtein(name, item);
            if lev as f64 <= name.len() as f64 / 3.0 || contains(item, name) {
                match alternatives
                    .iter_mut()
                    .find(|(existing, _)| existing.as_slice() == item)
                {
                    Some(entry) => entry.1 = lev,
                    None => alternatives.push((item.to_vec(), lev)),
                }
            }
        }
        if alternatives.is_empty() {
            return;
        }
        // `asort()` is stable since PHP 8.0.
        alternatives.sort_by_key(|&(_, lev)| lev);
        let mut message = String::from(" Did you mean \"");
        for (i, (item, _)) in alternatives.iter().enumerate() {
            if i > 0 {
                message.push_str("\", \"");
            }
            message.push_str(&String::from_utf8_lossy(item));
        }
        message.push_str("\"?");
        self.append_message(&message);
    }

    /// The final message: the raw message with ` in "<name>"`, ` at line N` and ` column C` inserted before a
    /// trailing `.` or `?`. The message of an error that is not a Twig error (a `LogicException`, an
    /// [`ErrorKind::Php`] throwable) is its raw message.
    ///
    /// Twig: `Error::updateRepr()` (TWIG/src/Error/Error.php), i.e. what `getMessage()` returns.
    pub fn message(&self) -> String {
        let inner = &*self.inner;
        let mut message = inner.raw_message.clone();
        if !inner.kind.is_twig_error() {
            return message;
        }
        let punctuation = match message.as_bytes().last() {
            Some(b'.') => Some('.'),
            Some(b'?') => Some('?'),
            _ => None,
        };
        if punctuation.is_some() {
            message.pop();
        }
        if let Some(source) = &inner.source {
            let name = source.name();
            // `if ($this->source && $this->source->getName())`: PHP truthiness, so "0" counts as no name.
            if !name.is_empty() && name != "0" {
                let _ = write!(message, " in \"{name}\"");
            }
        }
        if inner.line > 0 {
            let _ = write!(message, " at line {}", inner.line);
            if let Some(column) = inner.column {
                let _ = write!(message, " column {column}");
            }
        }
        if let Some(punctuation) = punctuation {
            message.push(punctuation);
        }
        message
    }
}

impl Error {
    /// The lines of the template source around the error's line: `radius` lines before and after it, with the
    /// template name, path, line and column, for error pages and logs of development builds.
    ///
    /// `None` when the error has no source or no line (`template_line() <= 0`), or when the line is not in the code.
    /// A template compiled without `debug` reports a source without code at runtime (`getSourceContext()->getCode()`
    /// is `''` in Twig), but the environment keeps its code for the excerpt, so the excerpt does not need `debug`.
    /// Lines end at `"\n"`, `"\r\n"` and `"\r"`, as Twig's lexer counts them; bytes that are not UTF-8 are replaced
    /// with U+FFFD.
    ///
    /// ```
    /// use twig::{Array, Environment, loader::ArrayLoader};
    ///
    /// let env = Environment::new(ArrayLoader::new([(
    ///     "page.html",
    ///     "<ul>\n{% for item in items %}\n  <li>{{ item.name|upper }</li>\n{% endfor %}\n</ul>",
    /// )]));
    /// let error = env.render("page.html", Array::new()).unwrap_err();
    /// let excerpt = error.source_excerpt(1).expect("the error has a line");
    /// assert_eq!((excerpt.name.as_str(), excerpt.line, excerpt.column), ("page.html", 3, Some(26)));
    /// assert_eq!(excerpt.first_line, 2);
    /// assert_eq!(excerpt.lines, ["{% for item in items %}", "  <li>{{ item.name|upper }</li>", "{% endfor %}"]);
    /// assert_eq!(excerpt.error_line(), Some("  <li>{{ item.name|upper }</li>"));
    /// ```
    pub fn source_excerpt(&self, radius: usize) -> Option<SourceExcerpt> {
        let source = self.inner.source.as_ref()?;
        let line = usize::try_from(self.inner.line)
            .ok()
            .filter(|&line| line > 0)?;
        let code = source.excerpt_code();
        let first_line = line.saturating_sub(radius).max(1);
        let mut lines = Vec::new();
        let mut found = false;
        for (index, text) in split_lines(code).enumerate() {
            let number = index + 1;
            if number < first_line {
                continue;
            }
            if number > line.saturating_add(radius) {
                break;
            }
            found |= number == line;
            lines.push(String::from_utf8_lossy(text).into_owned());
        }
        if !found {
            return None;
        }
        Some(SourceExcerpt {
            name: source.name().to_owned(),
            path: source.path().to_owned(),
            line,
            column: self.inner.column,
            first_line,
            lines,
        })
    }

    /// The report of `{:#}` and `{:?}`.
    fn write_report(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.class_name(), self.message())?;
        if let Some(excerpt) = self.source_excerpt(REPORT_RADIUS) {
            write!(f, "\n{excerpt}")?;
        } else if let Some(source) = &self.inner.source
            && self.inner.line > 0
        {
            let place = if source.path().is_empty() {
                source.name()
            } else {
                source.path()
            };
            write!(f, "\n --> {place}:{}", self.inner.line)?;
        }
        let mut next = Cause::after(self);
        while let Some(cause) = next {
            next = match cause {
                Cause::Std(error) => match error.downcast_ref::<Error>() {
                    Some(twig) => {
                        write!(f, "\ncaused by: {}: {}", twig.class_name(), twig.message())?;
                        Cause::after(twig)
                    }
                    None => match error.downcast_ref::<PhpError>() {
                        Some(php) => {
                            write!(f, "\ncaused by: {php}")?;
                            php.previous().map(Cause::Php)
                        }
                        None => {
                            write!(f, "\ncaused by: {error}")?;
                            error.source().map(Cause::Std)
                        }
                    },
                },
                Cause::Php(php) => {
                    write!(f, "\ncaused by: {php}")?;
                    php.previous().map(Cause::Php)
                }
            };
        }
        Ok(())
    }
}

/// A link of the chain of previous errors a report lists.
#[derive(Clone, Copy)]
enum Cause<'a> {
    Std(&'a (dyn std::error::Error + 'static)),
    Php(&'a PhpError),
}

impl<'a> Cause<'a> {
    /// The error before `error`: its previous error, else the previous error of the PHP throwable it stands for.
    fn after(error: &'a Error) -> Option<Cause<'a>> {
        std::error::Error::source(error)
            .map(Cause::Std)
            .or_else(|| error.inner.php.as_ref()?.previous().map(Cause::Php))
    }
}

/// The lines before and after the error line that a report shows.
const REPORT_RADIUS: usize = 2;

/// The characters of a line a report shows; a longer line is cut around the column.
const REPORT_WIDTH: usize = 120;

/// The lines of template code: `"\r\n"`, `"\r"` and `"\n"` end a line (Twig's lexer normalises the first two to the
/// third before it counts lines); the text after the last line break is the last line, empty or not.
fn split_lines(code: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = Some(code);
    std::iter::from_fn(move || {
        let text = rest?;
        match text.iter().position(|&b| b == b'\n' || b == b'\r') {
            Some(end) => {
                let skip = if text[end] == b'\r' && text.get(end + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
                rest = Some(&text[end + skip..]);
                Some(&text[..end])
            }
            None => {
                rest = None;
                Some(text)
            }
        }
    })
}

/// Lines of a template around the line of an error: what [`Error::source_excerpt`] returns.
///
/// Its [`Display`](fmt::Display) is the frame of an error report, without the message: the location, then the lines
/// numbered, the error line marked with `>` and, when the column is known, a `^` under it.
///
/// ```
/// use twig::{Array, Environment, loader::ArrayLoader};
///
/// let env = Environment::new(ArrayLoader::new([("index.html", "<h1>\n{{ title|upper }\n</h1>")]));
/// let excerpt = env.render("index.html", Array::new()).unwrap_err().source_excerpt(1).unwrap();
/// assert_eq!(
///     excerpt.to_string(),
///     " --> index.html:2:16\n  |\n1 | <h1>\n2 > {{ title|upper }\n  |                ^\n3 | </h1>",
/// );
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SourceExcerpt {
    /// The template name ([`Source::name`]).
    pub name: String,
    /// The template path, `""` when the loader gives none ([`Source::path`]).
    pub path: String,
    /// The 1-based line of the error ([`Error::template_line`]).
    pub line: usize,
    /// The 1-based column of the error, in bytes, when known ([`Error::template_column`]).
    pub column: Option<usize>,
    /// The number of the first line of [`lines`](Self::lines).
    pub first_line: usize,
    /// The lines, without their line breaks.
    pub lines: Vec<String>,
}

impl SourceExcerpt {
    /// The line of the error.
    pub fn error_line(&self) -> Option<&str> {
        self.lines
            .get(self.line.checked_sub(self.first_line)?)
            .map(String::as_str)
    }

    /// The lines with their numbers.
    pub fn numbered_lines(&self) -> impl Iterator<Item = (usize, &str)> {
        self.lines
            .iter()
            .enumerate()
            .map(|(index, line)| (self.first_line + index, line.as_str()))
    }
}

impl fmt::Display for SourceExcerpt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let place = if self.path.is_empty() {
            &self.name
        } else {
            &self.path
        };
        let last = self.first_line + self.lines.len().saturating_sub(1);
        let width = last.to_string().len();
        write!(f, "{:width$}--> {place}:{}", "", self.line)?;
        if let Some(column) = self.column {
            write!(f, ":{column}")?;
        }
        write!(f, "\n{:width$} |", "")?;
        for (number, text) in self.numbered_lines() {
            if number != self.line {
                let (shown, _) = clip(text, None);
                write!(f, "\n{number:>width$} | {shown}")?;
                continue;
            }
            // the column counts bytes of the line; the caret goes under the character holding that byte
            let caret = self.column.map(|column| {
                let bytes = text.as_bytes();
                let mut offset = column.saturating_sub(1).min(bytes.len());
                while !text.is_char_boundary(offset) {
                    offset -= 1;
                }
                text[..offset].chars().count()
            });
            let (shown, caret) = clip(text, caret);
            write!(f, "\n{number:>width$} > {shown}")?;
            if let Some(caret) = caret {
                let pad: String = shown
                    .chars()
                    .take(caret)
                    .map(|c| if c == '\t' { '\t' } else { ' ' })
                    .collect();
                write!(f, "\n{:width$} | {pad}^", "")?;
            }
        }
        Ok(())
    }
}

/// A line cut to [`REPORT_WIDTH`] characters around `caret` (a character index), with `...` where it is cut, and
/// the caret's index in the cut line.
fn clip(text: &str, caret: Option<usize>) -> (std::borrow::Cow<'_, str>, Option<usize>) {
    let length = text.chars().count();
    if length <= REPORT_WIDTH {
        return (text.into(), caret);
    }
    let start = caret.map_or(0, |caret| {
        caret
            .saturating_sub(REPORT_WIDTH / 2)
            .min(length - REPORT_WIDTH)
    });
    let end = start + REPORT_WIDTH;
    let mut shown: String = if start > 0 {
        "...".into()
    } else {
        String::new()
    };
    let offset = shown.chars().count();
    shown.extend(text.chars().skip(start).take(REPORT_WIDTH));
    if end < length {
        shown.push_str("...");
    }
    (shown.into(), caret.map(|caret| caret - start + offset))
}

/// `{}` is Twig's `getMessage()` ([`message`](Error::message)); `{:#}` is the [report](Error#reports): the class and
/// message, the location, an excerpt of the source with the line marked and the previous errors.
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if f.alternate() {
            self.write_report(f)
        } else {
            f.write_str(&self.message())
        }
    }
}

/// `{:?}` is the [report](Error#reports), so that an error a `main() -> twig::Result<()>` returns, or that
/// `unwrap()` panics with, shows where it happened; `{:#?}` lists the fields (on one line).
impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if f.alternate() {
            // on one line: pretty printing would nest an indentation adapter per previous error
            write!(f, "{:?}", Fields(self))
        } else {
            self.write_report(f)
        }
    }
}

/// The fields of an error, as `{:#?}` lists them.
struct Fields<'a>(&'a Error);

impl fmt::Debug for Fields<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let inner = &*self.0.inner;
        f.debug_struct("Error")
            .field("kind", &inner.kind)
            .field("raw_message", &inner.raw_message)
            .field("line", &inner.line)
            .field("column", &inner.column)
            .field("source", &inner.source.as_ref().map(Source::name))
            .field("previous", &Grown(&inner.previous.as_deref().map(Previous)))
            .field("php", &inner.php)
            .finish()
    }
}

/// A previous error in the fields of `{:#?}`: the fields again for a Twig error, its `Debug` for another error.
struct Previous<'a>(&'a (dyn std::error::Error + Send + Sync + 'static));

impl fmt::Debug for Previous<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0.downcast_ref::<Error>() {
            Some(error) => Fields(error).fmt(f),
            None => fmt::Debug::fmt(self.0, f),
        }
    }
}

/// The `Debug` of a previous error with stack growth: a chain of previous errors is as long as the host makes it.
struct Grown<'a, T>(&'a T);

impl<T: fmt::Debug> fmt::Debug for Grown<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if crate::value::stack::is_critical() {
            return f.write_str("..");
        }
        crate::value::stack::ensure_sufficient_stack(|| self.0.fmt(f))
    }
}

impl Drop for Inner {
    /// Drops the previous error with stack growth: the last handle of an error may hold the last handle of its
    /// previous error, and so on down a chain as long as the host makes it.
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take() {
            crate::value::stack::drop_nested(previous);
        }
    }
}

impl From<crate::value::stack::StackLimit> for Error {
    /// A template that nests deeper than the stack of the thread allows does not compile.
    fn from(_: crate::value::stack::StackLimit) -> Self {
        Error::syntax(crate::value::stack::StackLimit::MESSAGE)
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.inner
            .previous
            .as_deref()
            .map(|previous| previous as &(dyn std::error::Error + 'static))
    }
}

/// PHP `str_contains($haystack, $needle)`.
fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    needle.is_empty()
        || haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

/// The Levenshtein distance of two byte strings with unit insertion, replacement and deletion costs.
///
/// Port of `reference_levdist()` behind PHP's `levenshtein()` with its default costs
/// (PHPSRC/ext/standard/levenshtein.c).
pub fn levenshtein(string1: &[u8], string2: &[u8]) -> usize {
    let (cost_ins, cost_rep, cost_del) = (1, 1, 1);
    if string1.is_empty() {
        return string2.len() * cost_ins;
    }
    if string2.is_empty() {
        return string1.len() * cost_del;
    }
    let mut p1: Vec<usize> = (0..=string2.len()).map(|i2| i2 * cost_ins).collect();
    let mut p2: Vec<usize> = vec![0; string2.len() + 1];
    for &c1 in string1 {
        p2[0] = p1[0] + cost_del;
        for (i2, &c2) in string2.iter().enumerate() {
            let mut c0 = p1[i2] + if c1 == c2 { 0 } else { cost_rep };
            let deletion = p1[i2 + 1] + cost_del;
            if deletion < c0 {
                c0 = deletion;
            }
            let insertion = p2[i2] + cost_ins;
            if insertion < c0 {
                c0 = insertion;
            }
            p2[i2 + 1] = c0;
        }
        std::mem::swap(&mut p1, &mut p2);
    }
    p1[string2.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_like_update_repr() {
        let source = Source::new("", "index");
        let error = Error::syntax("Unclosed comment.")
            .with_line(2)
            .with_source(source.clone());
        assert_eq!(
            error.to_string(),
            "Unclosed comment in \"index\" at line 2."
        );
        let error = Error::syntax("Unexpected \"}\".")
            .with_line(1)
            .with_column(Some(6))
            .with_source(source.clone());
        assert_eq!(
            error.to_string(),
            "Unexpected \"}\" in \"index\" at line 1 column 6."
        );
        let error = Error::runtime("twig error with line")
            .with_line(42)
            .with_source(Source::new("", "t"));
        assert_eq!(
            error.to_string(),
            "twig error with line in \"t\" at line 42"
        );
        let error = Error::syntax("No line.")
            .with_line(0)
            .with_column(Some(3))
            .with_source(source);
        assert_eq!(error.to_string(), "No line in \"index\".");
        let error = Error::syntax("Nameless?")
            .with_line(3)
            .with_source(Source::new("", "0"));
        assert_eq!(error.to_string(), "Nameless at line 3?");
        assert_eq!(Error::syntax("").to_string(), "");
    }

    #[test]
    fn suggests_alternatives() {
        let mut error = Error::syntax("Unknown \"fo\" tag.")
            .with_line(1)
            .with_source(Source::new("", "index"));
        error.add_suggestions(b"fo", ["apply", "for", "if"]);
        assert_eq!(
            error.to_string(),
            "Unknown \"fo\" tag. Did you mean \"for\" in \"index\" at line 1?"
        );
        let mut error = Error::syntax("Unknown \"zzz\" tag.");
        error.add_suggestions(b"zzz", ["apply", "for"]);
        assert_eq!(error.raw_message(), "Unknown \"zzz\" tag.");
    }

    #[test]
    fn computes_php_levenshtein() {
        assert_eq!(levenshtein(b"", b""), 0);
        assert_eq!(levenshtein(b"", b"abc"), 3);
        assert_eq!(levenshtein(b"kitten", b"sitting"), 3);
        assert_eq!(levenshtein(b"sitting", b"kitten"), 3);
        assert_eq!(levenshtein("é".as_bytes(), b"e"), 2);
    }

    #[test]
    fn guesses_only_unknown_lines() {
        let source = Source::new("", "index");
        let mut error = Error::runtime("Boom.").with_source(source.clone());
        error.guess(|_| Some(4));
        assert_eq!(error.to_string(), "Boom in \"index\" at line 4.");
        error.guess(|_| panic!("a known line is kept"));

        let mut error = Error::runtime("Boom.").with_source(source.clone());
        error.guess(|_| None);
        assert_eq!(error.template_line(), 0);
        assert_eq!(error.to_string(), "Boom in \"index\".");

        let mut error = Error::runtime("Boom.").with_line(-7).with_source(source);
        error.guess(|error| {
            assert_eq!(error.template_line(), 0);
            None
        });
        assert_eq!(error.template_line(), 0);
    }

    #[test]
    fn carries_php_throwables() {
        let error = Error::php(PhpError::new(
            ThrowableClass::ErrorException,
            "file_get_contents(x): Failed to open stream: No such file or directory",
        ))
        .with_line(3)
        .with_source(Source::new("", "index"));
        assert_eq!(error.kind(), ErrorKind::Php);
        assert!(!error.kind().is_twig_error());
        assert_eq!(error.class_name(), "ErrorException");
        assert_eq!(
            error.to_string(),
            "file_get_contents(x): Failed to open stream: No such file or directory",
            "a PHP throwable's message is not decorated"
        );
        let logic = Error::php(PhpError::new(ThrowableClass::LogicException, "late"));
        assert_eq!(logic.kind(), ErrorKind::Logic);
        assert_eq!(logic.class_name(), "LogicException");
        assert_eq!(
            Error::php(PhpError::value_error("x")).class_name(),
            "ValueError"
        );
        assert_eq!(
            Error::new(
                ErrorKind::SecurityNotAllowedFilter,
                "Filter \"x\" is not allowed."
            )
            .with_line(2)
            .with_source(Source::new("", "index"))
            .to_string(),
            "Filter \"x\" is not allowed in \"index\" at line 2."
        );
        assert!(ErrorKind::SecurityNotAllowedFilter.is_security_error());
        assert!(ErrorKind::SecurityNotAllowedFilter.is_twig_error());
        assert!(!ErrorKind::Runtime.is_security_error());
    }

    #[test]
    fn twig_errors_resolve_a_lazy_path_when_they_get_the_source() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let lazy = || {
            let counter = Arc::clone(&calls);
            Source::with_lazy_path("", "index", move || {
                counter.fetch_add(1, Ordering::SeqCst);
                "/path/to/index".to_owned()
            })
        };
        let _ = Error::php(PhpError::value_error("x")).with_source(lazy());
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "not a Twig error: no updateRepr()"
        );
        let error = Error::runtime("Boom.").with_source(lazy());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            error.source_context().map(Source::path),
            Some("/path/to/index")
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let mut error = Error::runtime("Boom.");
        error.set_source_context(Some(lazy()));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn exposes_the_previous_error() {
        let previous = Error::runtime("inner");
        let error = Error::runtime("outer").with_previous(previous);
        let source = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(source.as_deref(), Some("inner"));
    }
}
