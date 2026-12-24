//! `Twig\Environment`: options, extensions, globals, the template cache and the render entry points.

use std::any::Any;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard};

use crate::date::DateContext;
use crate::value::builtins::string::IconvBackend;
use crate::value::object::ClassRef;
use crate::value::stack;
use crate::value::{
    Array, Diagnostic, Level, PhpError, PhpResult, PhpString, ThrowableClass, Value,
};

use super::constants::Constants;
use super::named_table::NamedTable;
use super::regex::{RegexEngine, RustRegex};
use super::runtime_loader::RuntimeLoader;
use super::sandbox::{SandboxExtension, SecurityChecker, ensure_traits_allowed};
use super::template::{BlockRef, Template, TemplateWrapper, Traits};
use crate::ast::ConstantValue;
use crate::deprecation::{Deprecation, DeprecationSink};
use crate::error::{Error, Result};
use crate::escaper::DefaultStrategy;
use crate::extension::runtime::EscaperRuntime;
use crate::extension::runtime::misc::constants::find_enum;
use crate::extension::{
    CoreExtension, CoreSettings, EscaperExtension, Extension, ExtensionSet, IntoExtension,
    NodeVisitor, TokenParser, TwigFilter, TwigFunction, TwigTest, UndefinedFilterCallback,
    UndefinedFunctionCallback, UndefinedTestCallback, UndefinedTokenParserCallback,
};
use crate::lexer::LexerOptions;
use crate::lltl::{self, CompileOptions, EnumResolver, Program};
use crate::loader::Loader;
use crate::parser::{ParseContext, compile_source_error};
use crate::source::Source;
use crate::visitor::OptimizerExtension;
use crate::vm::Sink;

/// `Twig\Extension\YieldNotReadyExtension` (TWIG/src/Extension/YieldNotReadyExtension.php). With `use_yield`, Twig's
/// visitor rejects nodes that are not flagged `#[YieldReady]`; every node twig-rs compiles is yield-ready, so the
/// extension registers nothing and only keeps `has_extension()` and the extension list as in Twig.
#[derive(Debug)]
struct YieldNotReadyExtension;

impl Extension for YieldNotReadyExtension {
    fn class_name(&self) -> &str {
        "Twig\\Extension\\YieldNotReadyExtension"
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// What happens to PHP warnings, notices and deprecations raised while compiling and rendering (and to Twig's
/// deprecations).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum DiagnosticsPolicy {
    /// Discard them (PHP with `error_reporting(0)`).
    #[default]
    Ignore,
    /// Record them; [`Environment::take_notices`] returns them.
    Collect,
    /// Warnings and notices become exceptions (`ErrorException`, which Twig wraps like any other non-Twig exception),
    /// as PHPUnit's `convertWarningsToExceptions`/`convertNoticesToExceptions` do in Twig's test suite; deprecations
    /// are recorded.
    Error,
}

/// A recorded diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    /// A PHP warning, notice or deprecation.
    Php(Diagnostic),
    /// A deprecation raised with `trigger_deprecation()` (Twig's own, a deprecated callable, `{% deprecated %}`).
    Deprecation(Deprecation),
}

impl fmt::Display for Notice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Notice::Php(diagnostic) => write!(f, "{diagnostic}"),
            Notice::Deprecation(deprecation) => write!(f, "Deprecated: {deprecation}"),
        }
    }
}

/// The options of an environment, with Twig's names and defaults (`Environment::__construct()`,
/// TWIG/src/Environment.php).
///
/// Twig's `cache` option has no equivalent: compiled programs are kept in memory per environment (with `auto_reload`,
/// the time a template was compiled stands for the timestamp of its cache file).
#[derive(Debug, Clone)]
pub struct EnvironmentOptions {
    /// `debug` (default `false`).
    pub debug: bool,
    /// `charset` (default `UTF-8`, the only one the default [`iconv_backend`](Self::iconv_backend) knows); upper-cased
    /// like `setCharset()`, `UTF8` becomes `UTF-8`.
    pub charset: String,
    /// `strict_variables` (default `false`).
    pub strict_variables: bool,
    /// `autoescape` (default `html`): a strategy name (`name` guesses it from the template name), `false`, or a
    /// callback; given to the `EscaperExtension`.
    pub autoescape: DefaultStrategy,
    /// `auto_reload` (default: follows `debug`): compile a template again when its source changed since it was
    /// compiled. Each load of a template by name then asks the loader whether the template is still fresh
    /// ([`Environment::is_template_fresh`] with the time it was compiled; for a `FilesystemLoader`, a `stat` of the
    /// file) and compiles it again if not; a cached template object is used again only while the templates it holds
    /// on to (its traits, its resolved parent) are current, so edits of layouts, includes, imported macros, `use`d and
    /// embedded templates show on the next render. Off, a template is compiled once for the life of the environment
    /// and loading costs nothing more. See [Reloading templates](crate::guide::loaders_and_reload#reloading-templates).
    pub auto_reload: Option<bool>,
    /// `optimizations` (default `-1`, all).
    pub optimizations: i64,
    /// `use_yield` (default `false`; both modes render identically).
    pub use_yield: bool,
    /// The lexer options (Twig's `new Lexer($env, $options)`).
    pub lexer: LexerOptions,
    /// The maximum depth of nested template calls (twig-rs; PHP has no such limit). The calls of the renders a render
    /// runs inside of on the same thread count too (a filter, function or object method of the host rendering a
    /// template), and walks up the parents of templates are bounded by it on their own.
    pub max_depth: usize,
    /// The diagnostics policy.
    pub diagnostics: DiagnosticsPolicy,
    /// The charset converter, PHP's `iconv()`: what the `convert_encoding` filter, the escaping strategies under a
    /// charset other than UTF-8 and the other callables that convert from and to `charset` (`reverse`, `shuffle`,
    /// `random`) call. A `charset` it does not know is refused when a template loads (twig-rs; default
    /// [`default_iconv_backend()`]). It stays the environment's for its whole life.
    pub iconv_backend: Arc<dyn IconvBackend>,
    /// The regex engine of the `matches` operator (twig-rs; default [`RustRegex`], the syntax of the `regex` crate).
    /// It stays the environment's for its whole life.
    pub regex_engine: Arc<dyn RegexEngine>,
}

#[cfg(feature = "true-twig")]
impl EnvironmentOptions {
    /// The default options with the components that are exactly PHP's: PCRE2 for `matches`
    /// ([`PcreRegex`](super::PcreRegex)) and the charsets of PHP's `iconv()` ([`BasicIconv`](super::BasicIconv)). For
    /// templates that come from PHP and are not to be changed.
    ///
    /// ```
    /// use twig::loader::ArrayLoader;
    /// use twig::{Environment, EnvironmentOptions, context};
    ///
    /// let env = Environment::with_options(
    ///     ArrayLoader::new([("index", r"{{ word matches '/(.)\\1/' ? 'double' : 'single' }}")]),
    ///     EnvironmentOptions { strict_variables: true, ..EnvironmentOptions::true_twig() },
    /// );
    /// // a backreference, which the default engine does not have
    /// assert_eq!(env.render("index", context! { word => "coffee" })?, "double");
    /// # Ok::<(), twig::Error>(())
    /// ```
    pub fn true_twig() -> Self {
        EnvironmentOptions {
            iconv_backend: Arc::new(crate::value::builtins::string::BasicIconv),
            regex_engine: Arc::new(super::regex::PcreRegex),
            ..Self::default()
        }
    }
}

/// The default of [`EnvironmentOptions::max_depth`].
pub const DEFAULT_MAX_DEPTH: usize = 200;

/// The default of [`EnvironmentOptions::iconv_backend`] (and of [`EscaperRuntime::new`]):
/// [`Utf8Iconv`](crate::value::builtins::string::Utf8Iconv), which knows UTF-8 only and throws
/// `Error: iconv(): conversion of charset "X" is not supported by twig-rs` for any other charset.
pub fn default_iconv_backend() -> Arc<dyn IconvBackend> {
    Arc::new(crate::value::builtins::string::Utf8Iconv)
}

impl Default for EnvironmentOptions {
    fn default() -> Self {
        EnvironmentOptions {
            debug: false,
            charset: "UTF-8".to_owned(),
            strict_variables: false,
            autoescape: DefaultStrategy::html(),
            auto_reload: None,
            optimizations: -1,
            use_yield: false,
            lexer: LexerOptions::default(),
            max_depth: DEFAULT_MAX_DEPTH,
            diagnostics: DiagnosticsPolicy::Ignore,
            iconv_backend: default_iconv_backend(),
            regex_engine: Arc::new(RustRegex::new()),
        }
    }
}

/// Twig: `Environment::setCharset()`: upper case, `UTF8` → `UTF-8`.
fn normalize_charset(charset: &str) -> String {
    let upper = charset.to_ascii_uppercase();
    if upper == "UTF8" {
        "UTF-8".to_owned()
    } else {
        upper
    }
}

struct Options {
    debug: bool,
    charset: PhpString,
    strict_variables: bool,
    autoescape: DefaultStrategy,
    optimizations: i64,
    use_yield: bool,
    max_depth: usize,
    policy: DiagnosticsPolicy,
}

#[derive(Default)]
struct Globals {
    globals: Array,
    resolved: Option<Array>,
}

struct Inner {
    options: RwLock<Options>,
    loader: RwLock<Arc<dyn Loader>>,
    parse: RwLock<ParseContext>,
    runtime_initialized: AtomicBool,
    runtimes_installed: OnceLock<()>,
    globals: Mutex<Globals>,
    /// The class keys met so far, each with the id that stands for it in `programs` and `templates`.
    classes: RwLock<KeyMap<ClassId>>,
    /// `auto_reload` (read on every load, so kept apart from the other options).
    auto_reload: AtomicBool,
    /// The `charset` option names a charset the iconv backend does not know: no template loads.
    charset_refused: AtomicBool,
    /// The compiled files (template class families) by class.
    programs: RwLock<IdMap<ClassId, Compiled>>,
    /// Template instances that `auto_reload` replaced since a template was last compiled again: kept alive until
    /// then, for the renders that may still use them (a macro namespace holds its template weakly).
    retired: Mutex<Vec<Arc<Template>>>,
    /// The template instances by class and embedded-template index (Twig's class names, with `___N` for embedded
    /// templates).
    templates: RwLock<IdMap<InstanceKey, Arc<Template>>>,
    notices: Mutex<Vec<Notice>>,
    /// The runtimes registered with `add_runtime()` or created by the runtime loaders (`$this->runtimes`).
    runtimes: RwLock<HashMap<String, Arc<dyn Any + Send + Sync>>>,
    /// The runtime loaders (`addRuntimeLoader()`), in order.
    runtime_loaders: RwLock<Vec<Arc<dyn RuntimeLoader>>>,
    /// The checker of the `SandboxExtension`, fixed once the extensions are initialized.
    sandbox: OnceLock<Option<Arc<SecurityChecker>>>,
    date: DateContext,
    constants: RwLock<Constants>,
    /// The escaper runtime (`getRuntime(EscaperRuntime::class)`), created on first use with the charset of that
    /// moment.
    escaper: OnceLock<Arc<EscaperRuntime>>,
    /// The charset converter ([`EnvironmentOptions::iconv_backend`]).
    iconv: Arc<dyn IconvBackend>,
    /// The engine of `matches` ([`EnvironmentOptions::regex_engine`]).
    regex: Arc<dyn RegexEngine>,
}

/// A map by class key. A class key holds the loader's cache key, which for an `ArrayLoader` is the whole template code
/// (`$name.':'.$template`), and every `load()` by name looks one up: the keys are hashed with foldhash rather than
/// SipHash.
type KeyMap<V> = HashMap<Vec<u8>, V, foldhash::fast::RandomState>;

/// A map by class id: every `load()` looks one up too, after its class key.
type IdMap<K, V> = HashMap<K, V, foldhash::fast::RandomState>;

/// A template class family (Twig's class name without `___N`), standing for its class key: a template loading its
/// own embedded templates (`{% embed %}`) or itself as a trait finds them by it, without the key, which holds the
/// whole template code for an `ArrayLoader` (Twig's `Template::load()` derives the class from `static::class`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ClassId(u64);

/// A template class: its family and, for an embedded template, its index (`___N`).
type InstanceKey = (ClassId, Option<i64>);

/// Template instances by address (the instances `auto_reload` checked).
type PtrSet = HashSet<usize, foldhash::fast::RandomState>;

/// The program of the class `index` of a compiled file: the file's main template, or its embedded template `___N`.
fn class_program(family: &Arc<Program>, name: &str, index: Option<i64>) -> Result<Arc<Program>> {
    match index {
        None => Ok(Arc::clone(family)),
        Some(i) => match family.embedded_template(i) {
            Some(program) => Ok(Arc::clone(program)),
            None => Err(Error::runtime(format!(
                "Failed to load Twig template \"{name}\", index \"{i}\": cache might be corrupted."
            ))
            .with_source(family.source().clone())),
        },
    }
}

/// A compiled file in the environment's memory: Twig's compiled template cache entry.
#[derive(Clone)]
struct Compiled {
    family: Arc<Program>,
    /// When the file was compiled (Unix seconds, taken before the loader was asked for the source): the
    /// `$this->cache->getTimestamp($key)` that `auto_reload` gives `isTemplateFresh()`.
    compiled_at: i64,
    /// Whether it was loaded by name through the loader (not made by `createTemplate()`, whose code is part of its
    /// class key and never changes).
    by_name: bool,
}

/// The current time in Unix seconds (PHP's `time()`, what a cache file's modification time is when it is written).
fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

fn read<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|e| e.into_inner())
}

fn write<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(|e| e.into_inner())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The runtime class of the `escape` filter.
const ESCAPER_RUNTIME: &str = "Twig\\Runtime\\EscaperRuntime";

/// The identity of the next compiled template file.
static NEXT_FILE: AtomicU64 = AtomicU64::new(1);

thread_local! {
    /// How many template constructors run on this thread (traits load templates while a template is constructed).
    static CONSTRUCTING: Cell<usize> = const { Cell::new(0) };
}

/// The maximum nesting of template constructors (a template whose traits are being loaded loads its traits, which
/// load theirs): only a cycle of traits gets anywhere near it.
const MAX_CONSTRUCTION_DEPTH: usize = 64;

/// Counts a running template constructor; PHP recurses without limit when templates use each other as traits, a
/// twig-rs error stops it (reference/deviations.md).
struct ConstructionGuard;

impl ConstructionGuard {
    fn enter(max_depth: usize) -> Result<ConstructionGuard> {
        let depth = CONSTRUCTING.with(|depth| {
            let next = depth.get() + 1;
            depth.set(next);
            next
        });
        let guard = ConstructionGuard;
        if depth > max_depth {
            return Err(Error::logic(format!(
                "Maximum template call depth of {max_depth} reached (twig-rs limit)."
            )));
        }
        Ok(guard)
    }
}

impl Drop for ConstructionGuard {
    fn drop(&mut self) {
        CONSTRUCTING.with(|depth| depth.set(depth.get().saturating_sub(1)));
    }
}

/// Port of `Environment::encodeAutoescapeStrategy()` (TWIG/src/Environment.php): `false`, `string:<length>:<name>`,
/// or `invalid:<get_debug_type()>:<(int) (bool) value>` for whatever else a strategy callback returned.
fn encode_autoescape_strategy(strategy: &ConstantValue) -> Vec<u8> {
    let invalid = |type_name: &str, truthy: bool| {
        format!("invalid:{type_name}:{}", u8::from(truthy)).into_bytes()
    };
    match strategy {
        ConstantValue::Bool(false) => b"false".to_vec(),
        ConstantValue::String(name) => {
            let mut encoded = format!("string:{}:", name.len()).into_bytes();
            encoded.extend_from_slice(name);
            encoded
        }
        ConstantValue::Null => invalid("null", false),
        ConstantValue::Bool(true) => invalid("bool", true),
        ConstantValue::Int(i) => invalid("int", *i != 0),
        // `(bool) NAN` is true
        ConstantValue::Float(f) => invalid("float", *f != 0.0),
        ConstantValue::Array(elements) => invalid("array", !elements.is_empty()),
    }
}

/// Gives a compiled program (and the programs of its embedded templates) the source a template compiled without
/// `debug` reports at runtime (`ModuleNode::compileGetSourceContext()`, TWIG/src/Node/ModuleNode.php): no code, the
/// name, and for a template with a path, a path resolved when it is first needed
/// (`Source::createWithLazyPath('', $name, $this->getSourcePath(...))`, see [`TemplatePath`]), else
/// `new Source('', $name, '')`. `loader` is the loader the file was compiled with.
///
/// The code stays with the source for error excerpts ([`Error::source_excerpt`]), invisible to
/// [`Source::code`].
fn without_code(program: &mut Arc<Program>, loader: &Arc<dyn Loader>) {
    let code: Arc<[u8]> = Arc::from(program.source.code());
    strip_code(program, loader, &code);
}

/// [`without_code`] of a program and its embedded programs, which share the code of their file.
fn strip_code(program: &mut Arc<Program>, loader: &Arc<dyn Loader>, code: &Arc<[u8]>) {
    let program = Arc::make_mut(program);
    let name = program.source.name().to_owned();
    let source = if program.source.path().is_empty() {
        Source::new(Vec::new(), name)
    } else {
        let path = TemplatePath {
            name: name.clone(),
            path: program.source.path().to_owned(),
            compiled_with: Arc::clone(loader),
            instance: OnceLock::new(),
        };
        Source::with_path_resolver(Vec::new(), name, path)
    };
    program.source = source.with_retained_code(Arc::clone(code));
    for embedded in &mut program.embedded {
        // embedded programs nest as deep as templates nest `embed` tags
        stack::sufficient_stack_or((), || strip_code(embedded, loader, code));
    }
}

/// Whether `source` is the source [`without_code`] gave a program: its path is resolved when it is first needed
/// (`Source::createWithLazyPath('', $name, $this->getSourcePath(...))`), whether or not it is resolved yet.
pub(crate) fn has_lazy_path(source: &Source) -> bool {
    source.path_resolver::<TemplatePath>().is_some()
}

/// The lazily resolved path of a template compiled without `debug`: `$this->getSourcePath(...)`.
///
/// The resolved path is kept per program (by its [`Source`]); Twig keeps it per template instance
/// (`$this->sourcePath`), and an environment has one instance per program.
struct TemplatePath {
    /// `$this->getTemplateName()`.
    name: String,
    /// The path the source had when it was compiled.
    path: String,
    /// The loader the file was compiled with, asked while no instance of the program exists (a program compiled by
    /// [`Environment::compile_source`] and never loaded).
    compiled_with: Arc<dyn Loader>,
    /// `$this->loader`: the environment's loader when the first instance of the program was created
    /// (`Template::__construct()`, see [`Environment::construct`]).
    instance: OnceLock<Arc<dyn Loader>>,
}

impl crate::source::PathResolver for TemplatePath {
    /// Port of `Template::getSourcePath()` (TWIG/src/Template.php): the path of the source the template's loader gives
    /// for the template name, or `''` when the loader throws ("the path is needed when an error is reported: a failing
    /// loader must not replace that error"). A loader that cannot answer on the stack that is left says nothing about
    /// the path: it is then the one the template was compiled with, for this time. That is enough for a message; a
    /// decision about the sandbox fails (`SecurityChecker::decide()`).
    fn resolve(&self) -> std::result::Result<String, &str> {
        let loader = self.instance.get().unwrap_or(&self.compiled_with);
        match stack::checked(|| loader.get_source_context(&self.name)) {
            Ok(Ok(source)) => Ok(source.path().to_owned()),
            Ok(Err(_)) => Ok(String::new()),
            _ => Err(&self.path),
        }
    }
}

/// The block table of a trait while the constructor works on it (`$_trait_N_blocks`, a PHP array): entries in order,
/// an unset entry leaving a hole, found by name in constant time.
#[derive(Default)]
struct TraitBlocks {
    entries: Vec<Option<(PhpString, BlockRef)>>,
    positions: HashMap<PhpString, usize, foldhash::fast::RandomState>,
}

impl TraitBlocks {
    /// `$blocks[$name]`.
    fn get(&self, name: &[u8]) -> Option<&BlockRef> {
        let position = *self.positions.get(name)?;
        self.entries[position].as_ref().map(|(_, block)| block)
    }

    /// `$blocks[$name] = $block`: replaced in place, or appended.
    fn set(&mut self, name: PhpString, block: BlockRef) {
        match self.positions.get(name.as_bytes()) {
            Some(&position) => {
                if let Some(entry) = &mut self.entries[position] {
                    entry.1 = block;
                }
            }
            None => {
                self.positions.insert(name.clone(), self.entries.len());
                self.entries.push(Some((name, block)));
            }
        }
    }

    /// `unset($blocks[$name])`.
    fn unset(&mut self, name: &[u8]) {
        if let Some(position) = self.positions.remove(name) {
            self.entries[position] = None;
        }
    }

    /// `array_merge($this, $other)`.
    fn merge(&mut self, other: TraitBlocks) {
        for (name, block) in other.into_entries() {
            self.set(name, block);
        }
    }

    /// The entries in order.
    fn into_entries(self) -> impl Iterator<Item = (PhpString, BlockRef)> {
        self.entries.into_iter().flatten()
    }
}

mod sealed {
    #[allow(unnameable_types)] // that is what seals the trait
    pub trait Sealed {}
}

impl<T: AsRef<str> + ?Sized> sealed::Sealed for T {}
impl sealed::Sealed for TemplateWrapper {}

/// A template as [`Environment::load`] and the render methods take it: a name (`&str`, `&String`, ...) or a
/// [`TemplateWrapper`]. Twig: `string|TemplateWrapper $name`.
///
/// A wrapper is checked against the environment it is given to: it must have been loaded by that environment
/// ([`TemplateWrapper::is_owned_by`]).
pub trait TemplateRef: sealed::Sealed {
    /// The name of the template, for a name.
    fn template_name(&self) -> Option<&str>;

    /// The loaded template, for a wrapper.
    fn template_wrapper(&self) -> Option<&TemplateWrapper>;
}

impl<T: AsRef<str> + ?Sized> TemplateRef for T {
    fn template_name(&self) -> Option<&str> {
        Some(self.as_ref())
    }

    fn template_wrapper(&self) -> Option<&TemplateWrapper> {
        None
    }
}

impl TemplateRef for TemplateWrapper {
    fn template_name(&self) -> Option<&str> {
        None
    }

    fn template_wrapper(&self) -> Option<&TemplateWrapper> {
        Some(self)
    }
}

/// The modification time of the code of the extensions: Twig's `ExtensionSet::getLastModified()`, the newest
/// modification time of the files of the extension classes, which are part of the running executable here (`0` when
/// the operating system does not tell it). Taken once per process, as Twig keeps it per extension set.
fn extensions_last_modified() -> i64 {
    static LAST_MODIFIED: OnceLock<i64> = OnceLock::new();
    *LAST_MODIFIED.get_or_init(|| {
        std::env::current_exe()
            .and_then(std::fs::metadata)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |since| {
                i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
            })
    })
}

/// The Twig environment: the options, the extensions and everything they register, the globals, the loader and the
/// cache of loaded templates. Twig: `Twig\Environment` (TWIG/src/Environment.php).
///
/// An environment is a cheap handle (clones share it) that can be used from many threads. Extensions, filters,
/// functions, tests, token parsers and node visitors can be added until the extensions are initialized (the first
/// template load), after which Twig's `LogicException`s are returned, like Twig.
///
/// ```
/// use twig::loader::ArrayLoader;
/// use twig::runtime::Environment;
/// use twig::value::{Array, Value};
///
/// let env = Environment::new(ArrayLoader::new([("index", "{% for i in 1..3 %}{{ i }}{% endfor %} {{ greeting }}")]));
/// env.add_global("greeting", "hi")?;
/// assert_eq!(env.render("index", Array::new())?, "123 hi");
/// # Ok::<(), twig::Error>(())
/// ```
#[derive(Clone)]
pub struct Environment {
    inner: Arc<Inner>,
}

impl fmt::Debug for Environment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Environment")
            .field("charset", &self.charset())
            .field("strict_variables", &self.is_strict_variables())
            .finish_non_exhaustive()
    }
}

/// Reports compile-time deprecations to the environment.
struct EnvDeprecations<'a>(&'a Environment);

impl DeprecationSink for EnvDeprecations<'_> {
    fn report(&mut self, deprecation: Deprecation) {
        self.0.report_deprecation(deprecation);
    }
}

impl Environment {
    /// An environment with Twig's default options.
    pub fn new(loader: impl Loader + 'static) -> Self {
        Self::with_options(loader, EnvironmentOptions::default())
    }

    /// An environment with the given options. Twig: `new Environment($loader, $options)`, which registers the
    /// `CoreExtension`, the `EscaperExtension` with the `autoescape` strategy, the `YieldNotReadyExtension` and the
    /// `OptimizerExtension` with the `optimizations` mode.
    pub fn with_options(loader: impl Loader + 'static, options: EnvironmentOptions) -> Self {
        Self::with_shared_loader(Arc::new(loader), options)
    }

    /// An environment over a shared loader.
    pub fn with_shared_loader(loader: Arc<dyn Loader>, options: EnvironmentOptions) -> Self {
        let mut extensions = ExtensionSet::with_core_extensions();
        if let Some(escaper) = extensions.extension::<EscaperExtension>() {
            escaper.set_default_strategy(options.autoescape.clone());
        }
        // a fresh set accepts both extensions (Twig's order: core, escaper, yield-not-ready, optimizer)
        let _ = extensions.add_extension(Arc::new(YieldNotReadyExtension));
        let _ = extensions.add_extension(Arc::new(OptimizerExtension::new(options.optimizations)));
        extensions.set_regex_engine(Arc::clone(&options.regex_engine));
        let parse = ParseContext::with_lexer_options(extensions, options.lexer.clone());
        let auto_reload = options.auto_reload.unwrap_or(options.debug);
        Environment {
            inner: Arc::new(Inner {
                options: RwLock::new(Options {
                    debug: options.debug,
                    charset: PhpString::from(normalize_charset(&options.charset)),
                    strict_variables: options.strict_variables,
                    autoescape: options.autoescape,
                    optimizations: options.optimizations,
                    use_yield: options.use_yield,
                    max_depth: options.max_depth.max(1),
                    policy: options.diagnostics,
                }),
                loader: RwLock::new(loader),
                parse: RwLock::new(parse),
                runtime_initialized: AtomicBool::new(false),
                runtimes_installed: OnceLock::new(),
                globals: Mutex::new(Globals::default()),
                classes: RwLock::new(KeyMap::default()),
                auto_reload: AtomicBool::new(auto_reload),
                charset_refused: AtomicBool::new(
                    !options.iconv_backend.knows(options.charset.as_bytes()),
                ),
                programs: RwLock::new(IdMap::default()),
                retired: Mutex::new(Vec::new()),
                templates: RwLock::new(IdMap::default()),
                notices: Mutex::new(Vec::new()),
                runtimes: RwLock::new(HashMap::new()),
                runtime_loaders: RwLock::new(Vec::new()),
                sandbox: OnceLock::new(),
                date: DateContext::new(),
                constants: RwLock::new(Constants::new()),
                escaper: OnceLock::new(),
                iconv: options.iconv_backend,
                regex: options.regex_engine,
            }),
        }
    }

    /// The identity of the environment (`$this->env === $env`).
    pub(crate) fn id(&self) -> usize {
        Arc::as_ptr(&self.inner) as usize
    }

    /// Whether both handles are the same environment.
    pub(crate) fn same_as(&self, other: &Environment) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    // ---- options -------------------------------------------------------------------------------------------------

    /// The charset. Twig: `getCharset()`.
    pub fn charset(&self) -> String {
        read(&self.inner.options)
            .charset
            .to_string_lossy()
            .into_owned()
    }

    /// The charset as a PHP string (`$this->env->getCharset()` in compiled code).
    pub(crate) fn charset_value(&self) -> PhpString {
        read(&self.inner.options).charset.clone()
    }

    /// The regex engine of `matches` ([`EnvironmentOptions::regex_engine`]).
    pub fn regex_engine(&self) -> &dyn RegexEngine {
        &*self.inner.regex
    }

    /// The charset converter ([`EnvironmentOptions::iconv_backend`]): PHP's `iconv()` for the `convert_encoding`
    /// filter, the escaper (the default [`escaper_runtime`](Self::escaper_runtime) is created with it) and the other
    /// callables that convert from and to the charset.
    ///
    /// ```
    /// use std::sync::Arc;
    /// use twig::loader::ArrayLoader;
    /// use twig::runtime::{Environment, EnvironmentOptions, IconvBackend};
    /// use twig::value::{Array, Diagnostics, PhpResult, PhpString};
    ///
    /// /// UTF-8 to ISO-8859-1, whatever the names say.
    /// #[derive(Debug)]
    /// struct ToLatin1;
    ///
    /// impl IconvBackend for ToLatin1 {
    ///     fn iconv_bytes(
    ///         &self,
    ///         _from: &[u8],
    ///         _to: &[u8],
    ///         string: &[u8],
    ///         _diag: &mut dyn Diagnostics,
    ///     ) -> PhpResult<Option<PhpString>> {
    ///         let text = String::from_utf8_lossy(string);
    ///         let bytes: Vec<u8> = text.chars().map(|c| u8::try_from(c).unwrap_or(b'?')).collect();
    ///         Ok(Some(PhpString::from(bytes)))
    ///     }
    /// }
    ///
    /// let env = Environment::with_options(
    ///     ArrayLoader::new([("index", "{{ 'é'|convert_encoding('ISO-8859-1', 'UTF-8')|url_encode }}")]),
    ///     EnvironmentOptions { iconv_backend: Arc::new(ToLatin1), ..Default::default() },
    /// );
    /// assert_eq!(env.render("index", Array::new())?, "%E9");
    /// # Ok::<(), twig::Error>(())
    /// ```
    pub fn iconv_backend(&self) -> Arc<dyn IconvBackend> {
        Arc::clone(&self.inner.iconv)
    }

    /// The escaper runtime of the environment: the custom escapers ([`EscaperRuntime::set_escaper`]) and safe classes
    /// ([`EscaperRuntime::add_safe_class`]) of the `escape` filter and of auto-escaping.
    ///
    /// Twig: `getRuntime(EscaperRuntime::class)`: a runtime registered with [`add_runtime`](Self::add_runtime) under
    /// `Twig\Runtime\EscaperRuntime`, else the first one a [runtime loader](Self::add_runtime_loader) creates, else
    /// the default runtime loader's `new EscaperRuntime($this->charset)`; the first answer is kept (a runtime of
    /// another type than [`EscaperRuntime`] is skipped). The default runtime takes the charset of the moment it is
    /// created (the first call, or the first template that escapes), so a later [`set_charset`](Self::set_charset)
    /// changes `_charset` and the `needs_charset` callables but not escaping (VERIFIED with the oracle). It converts
    /// charsets with the environment's [`iconv_backend`](Self::iconv_backend); a registered runtime with the backend
    /// it was created with ([`EscaperRuntime::with_iconv_backend`]).
    ///
    /// This method cannot fail: when a runtime loader fails, it returns a default runtime that it does not keep, and
    /// loading a template that escapes reports the loader's error, as in Twig (the compiled constructor fetches the
    /// runtime).
    ///
    /// ```
    /// use std::sync::Arc;
    /// use twig::loader::ArrayLoader;
    /// use twig::runtime::Environment;
    /// use twig::value::{Array, Value, convert};
    ///
    /// let env = Environment::new(ArrayLoader::new([(
    ///     "index",
    ///     "{% autoescape 'csv' %}{{ cell }}{% endautoescape %}|{{ cell|e('csv')|raw }}",
    /// )]));
    /// env.escaper_runtime().set_escaper(
    ///     "csv",
    ///     Arc::new(|value, _charset, diag| {
    ///         let string = convert::to_string(value, diag)?.to_string_lossy().replace('"', "\"\"");
    ///         Ok(Value::from(format!("\"{string}\"")))
    ///     }),
    /// );
    /// let mut context = Array::new();
    /// context.insert("cell", Value::from("a\"b"));
    /// assert_eq!(env.render("index", context)?, r#""a""b"|"a""b""#);
    /// # Ok::<(), twig::Error>(())
    /// ```
    pub fn escaper_runtime(&self) -> Arc<EscaperRuntime> {
        self.try_escaper_runtime()
            .unwrap_or_else(|_| self.default_escaper_runtime())
    }

    /// `new EscaperRuntime($this->charset)` with the environment's iconv backend.
    fn default_escaper_runtime(&self) -> Arc<EscaperRuntime> {
        Arc::new(EscaperRuntime::with_iconv_backend(
            self.charset_value(),
            self.iconv_backend(),
        ))
    }

    /// [`escaper_runtime`](Self::escaper_runtime) with the errors of the runtime loaders.
    pub(crate) fn try_escaper_runtime(&self) -> Result<Arc<EscaperRuntime>> {
        if let Some(runtime) = self.inner.escaper.get() {
            return Ok(Arc::clone(runtime));
        }
        let registered = read(&self.inner.runtimes)
            .get(ESCAPER_RUNTIME)
            .cloned()
            .and_then(|runtime| runtime.downcast::<EscaperRuntime>().ok());
        let runtime = match registered {
            Some(runtime) => runtime,
            None => match self.load_runtime(ESCAPER_RUNTIME)? {
                Some(runtime) => runtime
                    .downcast::<EscaperRuntime>()
                    .unwrap_or_else(|_| self.default_escaper_runtime()),
                None => self.default_escaper_runtime(),
            },
        };
        Ok(Arc::clone(self.inner.escaper.get_or_init(|| runtime)))
    }

    /// `foreach ($this->runtimeLoaders as $loader) { if (null !== $runtime = $loader->load($class)) { return
    /// $runtime; } }`: the first runtime a runtime loader creates.
    fn load_runtime(&self, class: &str) -> Result<Option<Arc<dyn Any + Send + Sync>>> {
        let loaders = read(&self.inner.runtime_loaders).clone();
        for loader in loaders {
            if let Some(runtime) = loader.load(class)? {
                return Ok(Some(runtime));
            }
        }
        Ok(None)
    }

    /// Twig: `setCharset()`: upper case, `UTF8` → `UTF-8`. Templates fail to load under a charset the environment's
    /// [`iconv_backend`](Self::iconv_backend) does not [know](IconvBackend::knows): any but UTF-8 by default.
    pub fn set_charset(&self, charset: &str) {
        self.inner.charset_refused.store(
            !self.inner.iconv.knows(charset.as_bytes()),
            Ordering::Relaxed,
        );
        write(&self.inner.options).charset = PhpString::from(normalize_charset(charset));
    }

    /// Twig: `isDebug()`.
    pub fn is_debug(&self) -> bool {
        read(&self.inner.options).debug
    }

    /// Twig: `enableDebug()`.
    pub fn enable_debug(&self) {
        write(&self.inner.options).debug = true;
    }

    /// Twig: `disableDebug()`.
    pub fn disable_debug(&self) {
        write(&self.inner.options).debug = false;
    }

    /// Twig: `isAutoReload()`.
    pub fn is_auto_reload(&self) -> bool {
        self.inner.auto_reload.load(Ordering::Relaxed)
    }

    /// Twig: `enableAutoReload()`.
    pub fn enable_auto_reload(&self) {
        self.inner.auto_reload.store(true, Ordering::Relaxed);
    }

    /// Twig: `disableAutoReload()`.
    pub fn disable_auto_reload(&self) {
        self.inner.auto_reload.store(false, Ordering::Relaxed);
    }

    /// Twig: `isStrictVariables()`.
    pub fn is_strict_variables(&self) -> bool {
        read(&self.inner.options).strict_variables
    }

    /// Twig: `enableStrictVariables()` (templates loaded afterwards are compiled again).
    pub fn enable_strict_variables(&self) {
        write(&self.inner.options).strict_variables = true;
    }

    /// Twig: `disableStrictVariables()`.
    pub fn disable_strict_variables(&self) {
        write(&self.inner.options).strict_variables = false;
    }

    /// The `optimizations` option.
    pub fn optimizations(&self) -> i64 {
        read(&self.inner.options).optimizations
    }

    /// The `autoescape` option.
    pub fn autoescape(&self) -> DefaultStrategy {
        read(&self.inner.options).autoescape.clone()
    }

    /// Twig: `useYield()`.
    pub fn use_yield(&self) -> bool {
        read(&self.inner.options).use_yield
    }

    /// The maximum depth of nested template calls.
    pub fn max_depth(&self) -> usize {
        read(&self.inner.options).max_depth
    }

    /// Sets the maximum depth of nested template calls.
    pub fn set_max_depth(&self, depth: usize) {
        write(&self.inner.options).max_depth = depth.max(1);
    }

    // ---- extensions ----------------------------------------------------------------------------------------------

    /// Runs `f` with the extension set.
    pub fn with_extensions<R>(&self, f: impl FnOnce(&ExtensionSet) -> R) -> R {
        f(read(&self.inner.parse).extensions())
    }

    fn with_extensions_mut<R>(&self, f: impl FnOnce(&mut ExtensionSet) -> R) -> R {
        f(write(&self.inner.parse).extensions_mut())
    }

    /// Twig: `addExtension()`: an extension (`add_extension(DebugExtension::new())`) or a shared one
    /// (`Arc<dyn Extension>`, `Arc<E>`).
    ///
    /// # Errors
    ///
    /// Twig's `LogicException`s: `Unable to register extension "%s" as extensions have already been initialized.`,
    /// `Unable to register extension "%s" as it is already registered.`
    pub fn add_extension(&self, extension: impl IntoExtension) -> Result<()> {
        let extension = extension.into_extension();
        self.with_extensions_mut(|set| set.add_extension(extension))
    }

    /// Twig: `hasExtension()`.
    pub fn has_extension(&self, class: &str) -> bool {
        self.with_extensions(|set| set.has_extension(class))
    }

    /// Twig: `addFilter()`.
    ///
    /// # Errors
    ///
    /// `Unable to add filter "%s" as extensions have already been initialized.` and `Filter "%s" is already
    /// registered.`
    pub fn add_filter(&self, filter: impl Into<TwigFilter>) -> Result<()> {
        let filter = filter.into();
        self.with_extensions_mut(|set| set.add_filter(filter))
    }

    /// Twig: `addFunction()`.
    ///
    /// A function that needs the environment takes it from its call ([`Call::env`](crate::extension::Call::env)). One
    /// that holds a clone of the environment it is registered on keeps it alive for good: neither is ever freed. The
    /// same goes for filters, tests and extensions.
    ///
    /// # Errors
    ///
    /// As [`add_filter`](Self::add_filter), for functions.
    pub fn add_function(&self, function: impl Into<TwigFunction>) -> Result<()> {
        let function = function.into();
        self.with_extensions_mut(|set| set.add_function(function))
    }

    /// Twig: `addTest()`.
    ///
    /// # Errors
    ///
    /// As [`add_filter`](Self::add_filter), for tests.
    pub fn add_test(&self, test: impl Into<TwigTest>) -> Result<()> {
        let test = test.into();
        self.with_extensions_mut(|set| set.add_test(test))
    }

    /// Twig: `addTokenParser()`.
    ///
    /// # Errors
    ///
    /// `Unable to add a token parser as extensions have already been initialized.`
    pub fn add_token_parser(&self, parser: Arc<dyn TokenParser>) -> Result<()> {
        self.with_extensions_mut(|set| set.add_token_parser(parser))
    }

    /// Twig: `addNodeVisitor()`.
    ///
    /// # Errors
    ///
    /// `Unable to add a node visitor as extensions have already been initialized.`
    pub fn add_node_visitor(&self, visitor: Arc<dyn NodeVisitor>) -> Result<()> {
        self.with_extensions_mut(|set| set.add_node_visitor(visitor))
    }

    /// Twig: `registerUndefinedFilterCallback()`.
    pub fn register_undefined_filter_callback(&self, callback: UndefinedFilterCallback) {
        self.with_extensions_mut(|set| set.register_undefined_filter_callback(callback));
    }

    /// Twig: `registerUndefinedFunctionCallback()`.
    pub fn register_undefined_function_callback(&self, callback: UndefinedFunctionCallback) {
        self.with_extensions_mut(|set| set.register_undefined_function_callback(callback));
    }

    /// Twig: `registerUndefinedTestCallback()`.
    pub fn register_undefined_test_callback(&self, callback: UndefinedTestCallback) {
        self.with_extensions_mut(|set| set.register_undefined_test_callback(callback));
    }

    /// Twig: `registerUndefinedTokenParserCallback()`.
    pub fn register_undefined_token_parser_callback(&self, callback: UndefinedTokenParserCallback) {
        self.with_extensions_mut(|set| set.register_undefined_token_parser_callback(callback));
    }

    /// Twig: `ExtensionSet::isInitialized()`: the registry was built or the runtime initialized (a template was
    /// loaded).
    pub fn is_initialized(&self) -> bool {
        self.inner.runtime_initialized.load(Ordering::Acquire)
            || self.with_extensions(ExtensionSet::is_initialized)
    }

    /// Twig: `ExtensionSet::initRuntime()` (on every template load): builds the registry, installs the runtimes of
    /// the core callables (once) and marks the runtime as initialized, which freezes the globals.
    fn init_runtime(&self) {
        self.inner.runtimes_installed.get_or_init(|| {
            self.with_extensions(|set| {
                set.initialize();
                crate::extension::runtime::install_runtimes(set);
            });
        });
        self.inner
            .runtime_initialized
            .store(true, Ordering::Release);
    }

    // ---- globals -------------------------------------------------------------------------------------------------

    /// Twig: `addGlobal()`: after initialization only an existing global may be updated.
    ///
    /// # Errors
    ///
    /// `Unable to add global "%s" as the runtime or the extensions have already been initialized.` (a
    /// `LogicException`).
    pub fn add_global(&self, name: &str, value: impl Into<Value>) -> Result<()> {
        let value = value.into();
        if self.is_initialized() && self.globals().get_sym(name.as_bytes()).is_none() {
            return Err(Error::logic(format!(
                "Unable to add global \"{name}\" as the runtime or the extensions have already been initialized."
            )));
        }
        let mut globals = lock(&self.inner.globals);
        let key = crate::value::ArrayKey::from_string(PhpString::from(name));
        match &mut globals.resolved {
            Some(resolved) => {
                resolved.insert(key, value);
            }
            None => {
                globals.globals.insert(key, value);
            }
        }
        Ok(())
    }

    /// Twig: `getGlobals()`: `array_merge($extensionGlobals, $this->globals)`, computed once after initialization.
    pub fn globals(&self) -> Array {
        let initialized = self.is_initialized();
        let mut globals = lock(&self.inner.globals);
        if initialized && let Some(resolved) = &globals.resolved {
            return resolved.clone();
        }
        let mut parts: Vec<Value> = self.with_extensions(|set| {
            set.extensions()
                .iter()
                .filter_map(|extension| extension.globals())
                .map(Value::Array)
                .collect()
        });
        let extension_globals = if parts.is_empty() {
            Array::new()
        } else {
            crate::value::builtins::array::array_merge(&std::mem::take(&mut parts))
                .unwrap_or_default()
        };
        let merged = crate::value::builtins::array::array_merge(&[
            Value::Array(extension_globals),
            Value::Array(globals.globals.clone()),
        ])
        .unwrap_or_default();
        if initialized {
            globals.resolved = Some(merged.clone());
        }
        merged
    }

    /// Forgets the globals computed once the environment is initialized, so that the next
    /// [`globals`](Self::globals) asks the extensions for theirs again (Twig: `resetGlobals()`, called between the
    /// requests of a long-running process). The values [`add_global`](Self::add_global) changed after
    /// initialization are forgotten too: the globals come back to what extensions give and what was added before.
    ///
    /// ```
    /// use std::any::Any;
    /// use std::sync::Arc;
    /// use std::sync::atomic::{AtomicI64, Ordering};
    /// use twig::extension::Extension;
    /// use twig::{Array, Environment, context, loader::ArrayLoader};
    ///
    /// /// The globals of a request.
    /// struct RequestExtension(AtomicI64);
    ///
    /// impl Extension for RequestExtension {
    ///     fn globals(&self) -> Option<Array> {
    ///         Some(context! { request => self.0.fetch_add(1, Ordering::SeqCst) })
    ///     }
    ///
    ///     fn as_any(&self) -> &dyn Any {
    ///         self
    ///     }
    /// }
    ///
    /// let env = Environment::new(ArrayLoader::new([("index", "request {{ request }}")]));
    /// env.add_extension(Arc::new(RequestExtension(AtomicI64::new(1))))?;
    /// assert_eq!(env.render("index", Array::new())?, "request 1");
    /// // the globals are computed once
    /// assert_eq!(env.render("index", Array::new())?, "request 1");
    /// env.reset_globals();
    /// assert_eq!(env.render("index", Array::new())?, "request 2");
    /// # Ok::<(), twig::Error>(())
    /// ```
    pub fn reset_globals(&self) {
        // `$this->resolvedGlobals = null; $this->extensionSet->resetGlobals();` (the extensions are asked for their
        // globals whenever the merged globals are computed)
        lock(&self.inner.globals).resolved = None;
    }

    // ---- loader --------------------------------------------------------------------------------------------------

    /// The loader. Twig: `getLoader()`.
    pub fn loader(&self) -> Arc<dyn Loader> {
        Arc::clone(&read(&self.inner.loader))
    }

    /// Replaces the loader. Twig: `setLoader()`.
    pub fn set_loader(&self, loader: impl Loader + 'static) {
        *write(&self.inner.loader) = Arc::new(loader);
    }

    // ---- templates -----------------------------------------------------------------------------------------------

    /// The key of the compiled class of the template `name`. Twig: `getTemplateClass()` (TWIG/src/Environment.php):
    /// the loader's cache key, the options that change compiled code (`getOptionsHash()`: `debug`,
    /// `strict_variables`, `use_yield`, `optimizations`; the extension signature and the PHP and Twig versions cannot
    /// change within an environment), then `:autoescape:` and the default escaping strategy resolved for that name
    /// (`EscaperExtension::getDefaultStrategy($name)`, asked on every call, so a strategy changed after compiling
    /// compiles the template again). When the `SandboxExtension` is registered, Twig then appends
    /// `ExtensionSet::getSandboxSignature()`, which cannot change within an environment either, but computing it
    /// initializes the extensions (`getTokenParsers()`, TWIG/src/ExtensionSet.php): an invalid optimizer mode fails
    /// there, so `load()` throws it unwrapped ([`ParseContext::initialize_extensions`]).
    ///
    /// # Errors
    ///
    /// The error of a default strategy callback, then (with the `SandboxExtension`) the `InvalidArgumentException`
    /// of an invalid optimizer mode.
    /// The id of the class of `key` (a class key): the one it was given when it was first met.
    fn class_id(&self, key: Vec<u8>) -> ClassId {
        if let Some(&id) = read(&self.inner.classes).get(&key) {
            return id;
        }
        let mut classes = write(&self.inner.classes);
        let next = ClassId(classes.len() as u64);
        *classes.entry(key).or_insert(next)
    }

    fn class_key(&self, cache_key: Vec<u8>, name: &str) -> Result<Vec<u8>> {
        let mut key = cache_key;
        {
            use std::io::Write as _;
            let options = read(&self.inner.options);
            let _ = write!(
                key,
                "\0{}:{}:{}:{}",
                u8::from(options.debug),
                u8::from(options.strict_variables),
                u8::from(options.use_yield),
                options.optimizations
            );
        }
        let strategy = self.with_extensions(|set| {
            set.extension::<EscaperExtension>()
                .map(|escaper| escaper.default_strategy(name))
                .transpose()
        })?;
        if let Some(strategy) = strategy {
            key.extend_from_slice(b":autoescape:");
            key.extend_from_slice(&encode_autoescape_strategy(&strategy));
        }
        let parse = read(&self.inner.parse);
        if parse
            .extensions()
            .has_extension("Twig\\Extension\\SandboxExtension")
        {
            // `':sandbox:'.$this->extensionSet->getSandboxSignature()`
            parse.initialize_extensions(&mut EnvDeprecations(self))?;
        }
        Ok(key)
    }

    /// Loads a template: a name, or a wrapper this environment loaded, which comes back as it is. Twig:
    /// `Environment::load(string|TemplateWrapper $name)`.
    ///
    /// ```
    /// use twig::{Array, Environment, loader::ArrayLoader};
    ///
    /// let env = Environment::new(ArrayLoader::new([("index", "Hello")]));
    /// let index = env.load("index")?;
    /// assert_eq!(env.load(&index)?.render(Array::new())?, "Hello");
    /// assert_eq!(env.render(&index, Array::new())?, "Hello");
    ///
    /// let other = Environment::new(ArrayLoader::new([("index", "Hello")]));
    /// assert_eq!(
    ///     other.load(&index).unwrap_err().to_string(),
    ///     "A \"Twig\\TemplateWrapper\" can only be used with the \"Twig\\Environment\" that created it.",
    /// );
    /// # Ok::<(), twig::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The loader's errors (`Template "%s" is not defined.`), the errors of compiling the template and of resolving
    /// its traits; for a wrapper of another environment `A "Twig\TemplateWrapper" can only be used with the
    /// "Twig\Environment" that created it.` (a runtime error, [`TemplateWrapper::unwrap`]).
    pub fn load<N: TemplateRef + ?Sized>(&self, name: &N) -> Result<TemplateWrapper> {
        if let Some(wrapper) = name.template_wrapper() {
            // `$name->unwrap($this); return $name;`
            wrapper.unwrap(Some(self))?;
            return Ok(wrapper.clone());
        }
        let name = name.template_name().unwrap_or_default();
        Ok(TemplateWrapper::new(
            self.clone(),
            self.load_template(name)?,
        ))
    }

    /// The first template of `names` the loader knows (a single name is loaded without asking). Twig:
    /// `Environment::resolveTemplate()`.
    ///
    /// # Errors
    ///
    /// `Unable to find one of the following templates: "%s".` (a loader error), and the errors of loading.
    pub fn resolve_template(&self, names: &[&str]) -> Result<TemplateWrapper> {
        let loader = self.loader();
        for name in names {
            if names.len() != 1 && !stack::checked(|| loader.exists(name))? {
                continue;
            }
            return self.load(name);
        }
        Err(Error::loader(format!(
            "Unable to find one of the following templates: \"{}\".",
            names.join("\", \"")
        )))
    }

    /// Twig: `loadTemplate()` for a name: the cached instance of the template's class, or a freshly compiled and
    /// constructed one.
    pub(crate) fn load_template(&self, name: &str) -> Result<Arc<Template>> {
        self.load_template_index(name, None)
    }

    /// Twig: `loadTemplate(getTemplateClass($name), $name, $index)`.
    pub(crate) fn load_template_index(
        &self,
        name: &str,
        index: Option<i64>,
    ) -> Result<Arc<Template>> {
        let loader = self.loader();
        // what a loader makes of a stack that ends is no answer (`stack::checked()`)
        let cache_key = stack::checked(|| loader.get_cache_key(name))??;
        let key = self.class_id(self.class_key(cache_key, name)?);
        let reload = self.is_auto_reload();
        if reload {
            // `if (!$this->isAutoReload() || $this->isTemplateFresh($name, $this->cache->getTimestamp($key)))`
            self.refresh(key, name, &loader)?;
        }
        self.load_class(key, name, index, reload, |env| {
            let compiled_at = unix_now();
            let source = stack::checked(|| loader.get_source_context(name))??;
            Ok(Compiled {
                family: env.compile_loaded(&source, &loader)?,
                compiled_at,
                by_name: true,
            })
        })
    }

    /// Twig: `Template::load()` of a template naming itself: `loadTemplate(static::class without ___N, $name,
    /// $index)`, the class family of `this` (the loader is not asked).
    pub(crate) fn load_family(&self, this: &Template, index: Option<i64>) -> Result<Arc<Template>> {
        self.load_own(
            this.key(),
            this.name(),
            this.family(),
            this.by_name(),
            index,
        )
    }

    /// A template of the class family `key` (compiled file `family`) loaded by a template of that family: its embedded
    /// templates, or itself as a trait.
    fn load_own(
        &self,
        key: ClassId,
        name: &str,
        family: &Arc<Program>,
        by_name: bool,
        index: Option<i64>,
    ) -> Result<Arc<Template>> {
        let reload = self.is_auto_reload();
        if reload && !self.is_compiled(key, family) {
            // `auto_reload` compiled the file again while a template of the old file ran: that template gets the
            // templates of its own file (not cached)
            let program = class_program(family, name, index)?;
            self.init_runtime();
            return self.construct(program, Arc::clone(family), key, by_name);
        }
        let family = Arc::clone(family);
        self.load_class(key, name, index, reload, move |_| {
            Ok(Compiled {
                family,
                compiled_at: unix_now(),
                by_name,
            })
        })
    }

    /// Twig: `Environment::loadTemplate($cls, $name, $index)`: the cached instance, else an instance of the class
    /// (`___N`: the embedded template `index` of the file), compiling the file when it is not compiled yet.
    ///
    /// With `reload` (`auto_reload`), a cached instance is used again only while it is current
    /// ([`is_current`](Self::is_current)); otherwise a new instance replaces it, as Twig creates its instances again
    /// on the next request.
    fn load_class(
        &self,
        key: ClassId,
        name: &str,
        index: Option<i64>,
        reload: bool,
        compile: impl FnOnce(&Environment) -> Result<Compiled>,
    ) -> Result<Arc<Template>> {
        if self.inner.charset_refused.load(Ordering::Relaxed) {
            return Err(Error::runtime(format!(
                "The charset \"{}\" of the environment is not supported by twig-rs: templates and data are UTF-8.",
                self.charset()
            )));
        }
        let cached = read(&self.inner.templates).get(&(key, index)).cloned();
        let stale = match cached {
            Some(template) if !reload || self.is_current(&template) => {
                self.init_runtime();
                return Ok(template);
            }
            Some(_) => true,
            None => false,
        };
        let compiled = read(&self.inner.programs).get(&key).cloned();
        let compiled = match compiled {
            Some(compiled) => compiled,
            None => {
                let compiled = compile(self)?;
                write(&self.inner.programs)
                    .entry(key)
                    .or_insert(compiled)
                    .clone()
            }
        };
        let program = class_program(&compiled.family, name, index)?;
        // `$this->extensionSet->initRuntime(); return $this->loadedTemplates[$cls] = new $cls($this);`
        self.init_runtime();
        let template = self.construct(program, compiled.family, key, compiled.by_name)?;
        let mut templates = write(&self.inner.templates);
        if !stale {
            return Ok(Arc::clone(
                templates.entry((key, index)).or_insert(template),
            ));
        }
        let replaced = templates.insert((key, index), Arc::clone(&template));
        drop(templates);
        if let Some(replaced) = replaced {
            lock(&self.inner.retired).push(replaced);
        }
        Ok(template)
    }

    /// Whether `family` is the compiled file of the class family `key`.
    fn is_compiled(&self, key: ClassId, family: &Arc<Program>) -> bool {
        read(&self.inner.programs)
            .get(&key)
            .is_some_and(|compiled| Arc::ptr_eq(&compiled.family, family))
    }

    /// `auto_reload`: compiles the file of the class `key` (the template `name`) again when it is no longer fresh,
    /// `isTemplateFresh($name, $time)` with the time it was compiled. A file whose code has not changed (written again
    /// as it was, or modified in the second it was compiled, which Twig's `filemtime($path) < $time` counts as not
    /// fresh) is not compiled again, only fresh from now on; Twig compiles it again (twig-rs keeps the compiled code,
    /// so the compile-time deprecations are not reported a second time).
    ///
    /// The new file replaces the old one; the instances of the old one and those holding on to them are replaced
    /// when they are next loaded ([`is_current`](Self::is_current)).
    #[inline(never)]
    fn refresh(&self, key: ClassId, name: &str, loader: &Arc<dyn Loader>) -> Result<()> {
        let Some(compiled) = read(&self.inner.programs).get(&key).cloned() else {
            return Ok(());
        };
        if !compiled.by_name
            || (extensions_last_modified() <= compiled.compiled_at
                && stack::checked(|| loader.is_fresh(name, compiled.compiled_at))??)
        {
            return Ok(());
        }
        let compiled_at = unix_now();
        let source = stack::checked(|| loader.get_source_context(name))??;
        if source.code() == compiled.family.source().excerpt_code() {
            if let Some(entry) = write(&self.inner.programs).get_mut(&key)
                && Arc::ptr_eq(&entry.family, &compiled.family)
            {
                entry.compiled_at = compiled_at;
            }
            return Ok(());
        }
        let family = self.compile_loaded(&source, loader)?;
        write(&self.inner.programs).insert(
            key,
            Compiled {
                family,
                compiled_at,
                by_name: true,
            },
        );
        // the instances replaced since the last recompilation are no longer used by any render, except one that
        // outlived a whole edit
        let retired = std::mem::take(&mut *lock(&self.inner.retired));
        drop(retired);
        Ok(())
    }

    /// `auto_reload`: whether a cached instance can be used again: its file is the compiled file of its class, and
    /// each template it holds on to (traits, resolved parent, see [`Template::held_templates`]) is what its name
    /// loads now, compiled again first when it is no longer fresh, and current itself. Twig creates instances per
    /// request, so their traits and parents are loaded again on every request.
    #[inline(never)]
    fn is_current(&self, template: &Arc<Template>) -> bool {
        let mut seen = HashSet::default();
        self.is_current_in(template, &mut seen)
    }

    fn is_current_in(&self, template: &Arc<Template>, seen: &mut PtrSet) -> bool {
        if !seen.insert(Arc::as_ptr(template) as usize) {
            return true;
        }
        if !self.is_compiled(template.key(), template.family()) {
            return false;
        }
        template.held_templates().iter().all(|held| {
            // lineages of parents are as long as the host makes them
            stack::sufficient_stack_or(false, || self.is_still_loaded(held, seen))
        })
    }

    /// Whether the name of a template an instance holds on to still loads that template.
    fn is_still_loaded(&self, held: &Arc<Template>, seen: &mut PtrSet) -> bool {
        if held.by_name() {
            let loader = self.loader();
            let name = held.name();
            let key = match loader
                .get_cache_key(name)
                .and_then(|cache_key| self.class_key(cache_key, name))
            {
                Ok(key) => self.class_id(key),
                // the instance is made again, and loading the template reports the error
                Err(_) => return false,
            };
            if key != held.key() || self.refresh(key, name, &loader).is_err() {
                return false;
            }
        }
        self.is_current_in(held, seen)
    }

    /// Twig: the compiled constructor (`ModuleNode::compileConstructor()`): the sandbox checker is fetched
    /// (`CheckSecurityCallNode`), `parent::__construct($env)` takes the environment's loader (the one the lazily
    /// resolved path of the template asks, see [`TemplatePath`]), the escaper runtime is created, and the traits are
    /// resolved (`ensureTraitsAllowed()`, then per trait `$this->load()`, `isTraitable()`, `getBlocks()` and the
    /// renamed blocks).
    fn construct(
        &self,
        program: Arc<Program>,
        family: Arc<Program>,
        key: ClassId,
        by_name: bool,
    ) -> Result<Arc<Template>> {
        let _guard = ConstructionGuard::enter(self.max_depth().min(MAX_CONSTRUCTION_DEPTH))?;
        if program.security().is_some() {
            // `$this->sandbox = $env->getExtension(SandboxExtension::class)->getChecker();`
            self.with_extensions(|set| {
                set.get_extension("Twig\\Extension\\SandboxExtension")
                    .map(|_| ())
            })?;
        }
        // `$this->loader = $env->getLoader();` (the first instance of the program keeps it)
        if let Some(path) = program.source().path_resolver::<TemplatePath>() {
            let _ = path.instance.set(self.loader());
        }
        if program.uses_template_escaper() {
            // `$this->escaper = $env->getRuntime(EscaperRuntime::class)`
            self.try_escaper_runtime()?;
        }
        // traits load templates whose constructors load their traits
        if stack::is_low() {
            return Err(Error::runtime(stack::StackLimit::MESSAGE));
        }
        let traits = stack::ensure_sufficient_stack(|| {
            self.resolve_traits(&program, &family, key, by_name)
        })?;
        Ok(Arc::new(Template::new(
            program,
            family,
            key,
            self.id(),
            traits,
            by_name,
        )))
    }

    /// The trait part of the compiled constructor.
    fn resolve_traits(
        &self,
        program: &Arc<Program>,
        family: &Arc<Program>,
        key: ClassId,
        by_name: bool,
    ) -> Result<Traits> {
        let mut traits = Traits {
            blocks: Vec::new(),
            aliases: NamedTable::default(),
            templates: Vec::new(),
        };
        if program.traits().is_empty() {
            return Ok(traits);
        }
        ensure_traits_allowed(self, program)?;
        let mut all = TraitBlocks::default();
        for definition in program.traits() {
            let template_name = match &definition.template {
                Value::String(name) => name.clone(),
                other => PhpString::from(format!("{other:?}")),
            };
            let template = self.load_trait(
                program,
                family,
                key,
                by_name,
                &template_name,
                definition.line,
            )?;
            if !template.program().is_traitable() {
                return Err(Error::runtime(format!(
                    "Template \"{}\" cannot be used as a trait.",
                    template_name.to_string_lossy()
                ))
                .with_line(definition.line)
                .with_source(program.source().clone()));
            }
            let table = template.block_table();
            let mut blocks = TraitBlocks::default();
            for name in table.names() {
                if let Some(block) = table.get(name.as_bytes()) {
                    blocks.set(name.clone(), block.clone());
                }
            }
            for (name, alias) in &definition.targets {
                let Some(block) = blocks.get(name).cloned() else {
                    return Err(Error::runtime(format!(
                        "Block \"{}\" is not defined in trait \"{}\".",
                        String::from_utf8_lossy(name),
                        template_name.to_string_lossy()
                    ))
                    .with_line(definition.line)
                    .with_source(program.source().clone()));
                };
                // `$b["alias"] = $b["name"]; unset($b["name"]); $this->traitAliases["alias"] = "name";`
                let alias = match alias {
                    Value::String(alias) => alias.clone(),
                    other => PhpString::from(format!("{other:?}")),
                };
                blocks.set(alias.clone(), block);
                blocks.unset(name);
                traits.aliases.set(alias, PhpString::from(name.as_slice()));
            }
            all.merge(blocks);
            traits.templates.push(template);
        }
        traits.blocks = all.into_entries().collect();
        Ok(traits)
    }

    /// Twig: `Template::load()` from the constructor of a template using a trait: the template's own class family
    /// when the trait names it; a Twig error gets the template's source when it has none and the line of the `use`
    /// tag unless it has a line.
    fn load_trait(
        &self,
        program: &Arc<Program>,
        family: &Arc<Program>,
        key: ClassId,
        by_name: bool,
        name: &PhpString,
        line: i64,
    ) -> Result<Arc<Template>> {
        let result = if name.as_bytes() == program.name().as_bytes() {
            self.load_own(key, program.name(), family, by_name, None)
        } else {
            self.load_template_index(&name.to_string_lossy(), None)
        };
        result.map_err(|mut error| {
            if error.kind().is_twig_error() {
                if error.source_context().is_none() {
                    error.set_source_context(Some(program.source().clone()));
                }
                if error.template_line() <= 0 {
                    error.set_template_line(line);
                }
            }
            error
        })
    }

    /// Lexes, parses and compiles a template. Twig: `compileSource()`: Twig errors get the source; other errors
    /// become `An exception has been thrown during the compilation of a template ("%s").`
    ///
    /// The source of the compiled program ([`Program::source`], what the template reports at runtime: its
    /// `getSourceContext()`, the source of its runtime errors and of the source policy check) is the one
    /// `ModuleNode::compileGetSourceContext()` (TWIG/src/Node/ModuleNode.php) compiles. With `debug` it is `source`.
    /// Without, it has no code (`''`), and its path is resolved when it is first needed, through the loader of the
    /// template instance, or the environment's loader of this moment while the program has no instance (`''` if the
    /// loader fails then, see `without_code()`). Errors of the compilation itself keep `source` as given.
    ///
    /// # Errors
    ///
    /// The syntax errors of the template.
    pub fn compile_source(&self, source: &Source) -> Result<Arc<Program>> {
        self.compile_loaded(source, &self.loader())
    }

    /// [`compile_source`](Self::compile_source) of a source that `loader` gave: the lazily resolved path of the
    /// program asks `loader` again.
    fn compile_loaded(&self, source: &Source, loader: &Arc<dyn Loader>) -> Result<Arc<Program>> {
        let mut program = self.compile_module(source)?;
        // `compileGetSourceContext()` asks the compiled source for its path (a lazily resolved one is resolved now)
        source.path();
        if !self.is_debug() {
            without_code(&mut program, loader);
        }
        Ok(program)
    }

    /// The lexing, parsing and code generation of [`compile_source`](Self::compile_source).
    fn compile_module(&self, source: &Source) -> Result<Arc<Program>> {
        // one stack segment for the parser, the node visitors, the code generator and the drop of the syntax tree:
        // each of them would move to it by itself, a few dozen times for a template
        if stack::is_low() {
            return Err(Error::from(stack::StackLimit).with_source(source.clone()));
        }
        stack::ensure_sufficient_stack(|| {
            let mut deprecations = EnvDeprecations(self);
            let parse = read(&self.inner.parse);
            let module = parse.parse_template(source, &mut deprecations)?;
            // `enum_exists()` while compiling `enum()`/`enum_cases()`: the classes the environment knows
            let env = self.clone();
            let enums: EnumResolver = Arc::new(move |name| find_enum(&env, name));
            let options = CompileOptions {
                strict_variables: self.is_strict_variables(),
                sandboxed: parse
                    .extensions()
                    .has_extension("Twig\\Extension\\SandboxExtension"),
                debug: self.is_debug(),
                enums: Some(enums),
            };
            let file = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
            lltl::compile(&module, &options, file, &mut deprecations)
                .map_err(|error| compile_source_error(error, source))
        })
    }

    /// Renders a template (a name or a wrapper, see [`load`](Self::load)) to a string. Twig:
    /// `Environment::render()`.
    ///
    /// The context is anything that converts into an [`Array`]: [`context!`](crate::context), a `BTreeMap`, a
    /// `HashMap`, an `IndexMap`, an array of key-value pairs.
    ///
    /// # Errors
    ///
    /// Loading, compiling and rendering errors (see [`TemplateWrapper::render`]).
    pub fn render<N: TemplateRef + ?Sized>(
        &self,
        name: &N,
        context: impl Into<Array>,
    ) -> Result<String> {
        self.load(name)?.render(context)
    }

    /// Renders a template (a name or a wrapper) to bytes.
    ///
    /// # Errors
    ///
    /// Loading, compiling and rendering errors.
    pub fn render_bytes<N: TemplateRef + ?Sized>(
        &self,
        name: &N,
        context: impl Into<Array>,
    ) -> Result<Vec<u8>> {
        self.load(name)?.render_bytes(context)
    }

    /// Displays a template (a name or a wrapper) into `sink`: a `Vec<u8>`, any [`std::io::Write`] (see [`Sink`]).
    /// Twig: `Environment::display()`.
    ///
    /// # Errors
    ///
    /// Loading, compiling and rendering errors, and the errors of the sink.
    pub fn display<N: TemplateRef + ?Sized>(
        &self,
        name: &N,
        context: impl Into<Array>,
        sink: &mut dyn Sink,
    ) -> Result<()> {
        self.load(name)?.display(context, sink)
    }

    /// Whether a template compiled at `time` (a Unix timestamp) is still fresh: the code of the extensions has not
    /// changed since, and the loader says the template has not ([`Loader::is_fresh`]). Twig:
    /// `isTemplateFresh(string $name, int $time)` (`$this->extensionSet->getLastModified() <= $time &&
    /// $this->getLoader()->isFresh($name, $time)`), the check behind Twig's `auto_reload` option.
    ///
    /// Twig takes the modification time of the extensions from the files of their PHP classes; the code of Rust
    /// extensions is part of the running executable, whose modification time stands for it
    /// (`reference/deviations.md`). With [`auto_reload`](EnvironmentOptions::auto_reload), the environment asks this
    /// on every load of a template with the time it compiled the template, and compiles a stale one again.
    ///
    /// ```
    /// use std::time::{SystemTime, UNIX_EPOCH};
    /// use twig::{Environment, loader::ArrayLoader};
    ///
    /// let env = Environment::new(ArrayLoader::new([("page", "hey")]));
    /// let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
    /// assert!(env.is_template_fresh("page", now)?);
    /// // the extensions changed after 1970
    /// assert!(!env.is_template_fresh("page", 0)?);
    /// # Ok::<(), twig::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The errors of the loader's `is_fresh()` (`Template "%s" is not defined.`), when the extensions are fresh.
    pub fn is_template_fresh(&self, name: &str, time: i64) -> Result<bool> {
        Ok(extensions_last_modified() <= time
            && stack::checked(|| self.loader().is_fresh(name, time))??)
    }

    /// Renders template source code that no loader knows. Twig: `$twig->createTemplate($source)->render($context)`
    /// ([`create_template`](Self::create_template) without a name), the equivalent of `template_from_string()`.
    ///
    /// The template is named `__string_template__<xxh128 of the source>` in error messages and is not registered
    /// with the loader: other templates cannot include it by that name. Like every template, it is compiled once and
    /// kept by the environment, under its source; so rendering many different sources keeps them all, as Twig does
    /// for a process.
    ///
    /// ```
    /// use twig::{Environment, loader::ArrayLoader};
    ///
    /// let env = Environment::new(ArrayLoader::new([("layout", "[{% block body %}{% endblock %}]")]));
    /// let html = env.render_string(
    ///     "{% extends 'layout' %}{% block body %}Hello {{ name }}!{% endblock %}",
    ///     [("name", "Fabien")],
    /// )?;
    /// assert_eq!(html, "[Hello Fabien!]");
    /// let error = env.render_string("{{ name|nope }}", [("name", "Fabien")]).unwrap_err();
    /// assert_eq!(
    ///     error.to_string(),
    ///     "Unknown \"nope\" filter in \"__string_template__e447569389deda7aacdfc7238ab4517c\" at line 1."
    /// );
    /// # Ok::<(), twig::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Compiling and rendering errors.
    pub fn render_string(
        &self,
        source: impl AsRef<[u8]>,
        context: impl Into<Array>,
    ) -> Result<String> {
        self.create_template(source.as_ref(), None)?.render(context)
    }

    /// Creates a template from source code. Twig: `createTemplate()`: the template is named
    /// `__string_template__<xxh128 of the source>`, or `<name> (string template <hash>)`, and loaded through an
    /// `ArrayLoader` holding it (the environment's loader resolves everything else).
    ///
    /// # Errors
    ///
    /// The errors of compiling the template.
    pub fn create_template(&self, template: &[u8], name: Option<&str>) -> Result<TemplateWrapper> {
        let hash = crate::value::builtins::format::hash_xxh128(template);
        let hash = hash.to_string_lossy();
        let name = match name {
            Some(name) => format!("{name} (string template {hash})"),
            None => format!("__string_template__{hash}"),
        };
        // the ArrayLoader of the ChainLoader answers getCacheKey() with "name:source"
        let mut cache_key = name.as_bytes().to_vec();
        cache_key.push(b':');
        cache_key.extend_from_slice(template);
        let key = self.class_id(self.class_key(cache_key, &name)?);
        let source = Source::new(template.to_vec(), name.clone());
        let template = self.load_class(key, &name, None, self.is_auto_reload(), |env| {
            Ok(Compiled {
                family: env.compile_source(&source)?,
                compiled_at: unix_now(),
                by_name: false,
            })
        })?;
        Ok(TemplateWrapper::new(self.clone(), template))
    }

    // ---- diagnostics ---------------------------------------------------------------------------------------------

    /// The diagnostics policy.
    pub fn diagnostics_policy(&self) -> DiagnosticsPolicy {
        read(&self.inner.options).policy
    }

    /// Sets the diagnostics policy.
    pub fn set_diagnostics_policy(&self, policy: DiagnosticsPolicy) {
        write(&self.inner.options).policy = policy;
    }

    /// Removes and returns the recorded diagnostics and deprecations (policies [`DiagnosticsPolicy::Collect`] and
    /// [`DiagnosticsPolicy::Error`]).
    pub fn take_notices(&self) -> Vec<Notice> {
        std::mem::take(&mut *lock(&self.inner.notices))
    }

    /// Reports a PHP diagnostic under the environment's policy; with [`DiagnosticsPolicy::Error`] a warning or notice
    /// comes back as the exception to throw.
    pub(crate) fn report_diagnostic(
        &self,
        diagnostic: Diagnostic,
    ) -> std::result::Result<(), PhpError> {
        match self.diagnostics_policy() {
            DiagnosticsPolicy::Ignore => Ok(()),
            DiagnosticsPolicy::Collect => {
                lock(&self.inner.notices).push(Notice::Php(diagnostic));
                Ok(())
            }
            DiagnosticsPolicy::Error => {
                let level = diagnostic.level;
                let message = diagnostic.message.clone();
                lock(&self.inner.notices).push(Notice::Php(diagnostic));
                match level {
                    Level::Warning | Level::Notice => {
                        Err(PhpError::new(ThrowableClass::ErrorException, message))
                    }
                    Level::Deprecated | Level::UserDeprecated => Ok(()),
                }
            }
        }
    }

    /// Reports a deprecation (`trigger_deprecation()`).
    pub fn report_deprecation(&self, deprecation: Deprecation) {
        if self.diagnostics_policy() != DiagnosticsPolicy::Ignore {
            lock(&self.inner.notices).push(Notice::Deprecation(deprecation));
        }
    }

    // ---- dates, constants, sandbox ------------------------------------------------------------------------------

    /// The date context (default timezone, clock) of the date filters and functions ([`DateContext`] has an example).
    pub fn date_context(&self) -> &DateContext {
        &self.inner.date
    }

    /// Defines a global PHP constant for `constant()` and the `constant` test.
    pub fn add_constant(&self, name: &str, value: impl Into<Value>) {
        write(&self.inner.constants).add_constant(name, value.into());
    }

    /// Registers a class (its constants and enum cases become visible to `constant()`, `enum()`, ...).
    ///
    /// # Errors
    ///
    /// `Cannot declare class X, because the name is already in use`.
    pub fn add_class(&self, class: ClassRef) -> PhpResult<()> {
        write(&self.inner.constants).add_class(class)
    }

    /// Runs `f` with the constant and class registry.
    pub fn with_constants<R>(&self, f: impl FnOnce(&Constants) -> R) -> R {
        f(&read(&self.inner.constants))
    }

    /// The checker of the registered [`SandboxExtension`], if any (Twig:
    /// `getExtension(SandboxExtension::class)->getChecker()`).
    pub fn sandbox_checker(&self) -> Option<Arc<SecurityChecker>> {
        if let Some(checker) = self.inner.sandbox.get() {
            return checker.clone();
        }
        let checker = self.with_extensions(|set| {
            set.extension::<SandboxExtension>()
                .map(|extension| Arc::clone(extension.checker()))
        });
        if self.is_initialized() {
            let _ = self.inner.sandbox.set(checker.clone());
        }
        checker
    }

    /// Whether code of `source` runs sandboxed: `hasExtension(SandboxExtension) &&
    /// getChecker()->isSandboxed($source)`.
    pub fn is_sandboxed(&self, source: &Source) -> bool {
        self.sandbox_checker()
            .is_some_and(|checker| checker.is_sandboxed(Some(source)))
    }

    // ---- runtimes ------------------------------------------------------------------------------------------------

    /// Registers the runtime object of a runtime class, created beforehand (a
    /// [runtime loader](Self::add_runtime_loader) creates runtimes when they are first needed); the callables
    /// implemented by that class find it with [`runtime`](Self::runtime). For `render_sandboxed()`, register a
    /// [`SandboxBridgeRuntime`](super::SandboxBridgeRuntime) under its class name.
    pub fn add_runtime(&self, class: &str, runtime: Arc<dyn Any + Send + Sync>) {
        write(&self.inner.runtimes).insert(class.trim_start_matches('\\').to_owned(), runtime);
    }

    /// Adds a runtime loader, which [`runtime`](Self::runtime) asks for the runtime of a class the first time it is
    /// needed (after the loaders added before it). Twig: `addRuntimeLoader()`;
    /// [`FactoryRuntimeLoader`](super::FactoryRuntimeLoader) is Twig's `FactoryRuntimeLoader`.
    pub fn add_runtime_loader(&self, loader: Arc<dyn RuntimeLoader>) {
        write(&self.inner.runtime_loaders).push(loader);
    }

    /// The runtime object of a runtime class. Twig: `getRuntime()` (TWIG/src/Environment.php): a runtime registered
    /// with [`add_runtime`](Self::add_runtime) or created before, else the first one a
    /// [runtime loader](Self::add_runtime_loader) creates (kept from then on), else for
    /// `Twig\Runtime\EscaperRuntime` the [`escaper_runtime`](Self::escaper_runtime) (the default runtime loader),
    /// else the registered extension of that class (`hasExtension($class) && $extension instanceof $class`), which
    /// is kept as the runtime of the class from then on. For an extension, the returned value holds the `Arc<dyn
    /// Extension>`: downcast it to that type, then use [`Extension::as_any`] to reach the concrete extension. A
    /// leading backslash of `class` is ignored.
    ///
    /// # Errors
    ///
    /// What a runtime loader throws, and `Unable to load the "%s" runtime.` (a runtime error).
    pub fn runtime(&self, class: &str) -> Result<Arc<dyn Any + Send + Sync>> {
        let name = class.trim_start_matches('\\');
        if name == ESCAPER_RUNTIME {
            return Ok(self.try_escaper_runtime()?);
        }
        if let Some(runtime) = read(&self.inner.runtimes).get(name).cloned() {
            return Ok(runtime);
        }
        if let Some(runtime) = self.load_runtime(name)? {
            // `return $this->runtimes[$class] = $runtime;`
            return Ok(Arc::clone(
                write(&self.inner.runtimes)
                    .entry(name.to_owned())
                    .or_insert(runtime),
            ));
        }
        let extension = self.with_extensions(|set| set.get_extension(name).ok().cloned());
        match extension {
            Some(extension) => {
                // `return $this->runtimes[$class] = $extension;`
                let runtime: Arc<dyn Any + Send + Sync> = Arc::new(extension);
                Ok(Arc::clone(
                    write(&self.inner.runtimes)
                        .entry(name.to_owned())
                        .or_insert(runtime),
                ))
            }
            None => Err(Error::runtime(format!(
                "Unable to load the \"{class}\" runtime."
            ))),
        }
    }

    /// The settings of the environment's [`CoreExtension`]: the date and number defaults of the `date`,
    /// `date_modify` and `number_format` filters and the `date` function (a shared handle; Twig:
    /// `$twig->getExtension(CoreExtension::class)->setTimezone(...)` and the other setters).
    ///
    /// ```
    /// use twig::loader::ArrayLoader;
    /// use twig::runtime::Environment;
    /// use twig::value::{Array, Value};
    ///
    /// let env = Environment::new(ArrayLoader::new([("index", "{{ 0|date }}")]));
    /// let settings = env.core_settings();
    /// settings.set_date_format(Some(Value::from("Y-m-d H:i T")), None);
    /// let mut diagnostics = Vec::new();
    /// settings.set_timezone(env.date_context(), &Value::from("Europe/Paris"), &mut diagnostics)?;
    /// assert_eq!(env.render("index", Array::new()).unwrap(), "1970-01-01 01:00 CET");
    /// # Ok::<(), twig::value::PhpError>(())
    /// ```
    pub fn core_settings(&self) -> CoreSettings {
        self.with_extensions(|set| {
            set.extension::<CoreExtension>()
                .map(|core| core.settings().clone())
        })
        .unwrap_or_default()
    }
}
