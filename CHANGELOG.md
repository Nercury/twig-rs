# Changelog

All notable changes to twig-rs are documented in this file. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and twig follows
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## Unreleased — 0.2.0

The revival of twig-rs. The 2015–2017 work in progress (0.1: a lexer, an unfinished parser and an early compiler on
the `little` crate) was not usable; 0.2.0 is a new implementation whose target is to render templates exactly like
**Twig 3.31.1 on PHP 8.5.13**: the same output bytes, the same error classes and messages with template names and
lines, the same PHP warnings and deprecations, so that templates work copy-pasted from PHP projects. Deliberate and
known differences are listed in [`reference/deviations.md`](reference/deviations.md); anything else that differs is a
bug.

### Added

- The engine (crate `twig`): the lexer, the parser with the whole expression grammar and every core tag, the node
  visitors (correctness checks, auto-escaping with every strategy, the optimizer, the sandbox), a compiler to a
  low-level instruction set and a virtual machine with PHP's value semantics, every core filter, function and test,
  the sandbox, debug and string-loader extensions, and the array, filesystem and chain loaders. Data, filters,
  functions, tests, tags, extensions, loaders and security policies are Rust; one `Environment` serves many threads.
  PHP diagnostics (warnings, notices, deprecations) go to a policy of the environment instead of being printed.
- Conformance: all 500 runnable cases of Twig 3.31.1's integration fixtures pass, Twig's behaviour-level PHPUnit
  tests are ported, and the differences found by differential fuzzing against PHP are pinned by regression vectors.
- The PHP layer Twig runs on, in the same crate:
  - `twig::value`: PHP 8.5's value model (null, bool, int, float, byte strings, ordered arrays, objects), its
    operators, comparisons and conversions, float formatting, and the PHP builtins Twig calls;
  - Unicode 17.0 tables and mbstring-compatible case mapping;
  - a Rust port of timelib 2022.17 with timezonedb 2026.6, and PHP's `DateTime`, `DateTimeImmutable`, `DateTimeZone`,
    `DateInterval` and `DatePeriod`. `Environment::date_context()` sets the default timezone and the clock
    (`runtime::DateContext`, `FixedClock`);
  - with the `true-twig` feature PCRE2 10.44 as bundled with PHP (compiled from the vendored C sources, with the JIT).
- Cargo features of `twig`:
  - `serde` (default): `twig::to_context` and `twig::to_value` turn anything that implements serde's `Serialize` into
    template data; `default-features = false` builds twig without serde.
  - `true-twig`: compiles in PCRE2 for `matches` and the charsets other than UTF-8; an environment uses them with
    `EnvironmentOptions::true_twig()`. Needs a C compiler.
- The patterns of `matches` have the syntax of the `regex` crate between PHP's delimiters and modifiers (`RustRegex`), which
  is not PCRE's everywhere: the guide's page "Porting templates from PHP" lists what to change. `RegexEngine` and
  `EnvironmentOptions::regex_engine` make the engine replaceable.
- UTF-8 is the only charset (`Utf8Iconv`): an environment with another `charset` option loads no template, and `escape` and
  `convert_encoding` refuse other charsets with twig-rs's "not supported" error. With the `true-twig` feature,
  `EnvironmentOptions::true_twig()` has a clean-room converter (`BasicIconv`) for UTF-16, UTF-32, UCS-2, UCS-4, ASCII,
  ISO-8859-1, 218 other single-byte charsets, the CJK multi-byte charsets and ISO-2022-JP, -JP-2 and -KR (1,093 of
  glibc's 1,180 charset names). A host can set a converter of its own (`EnvironmentOptions::iconv_backend`).
- The host API of Twig's public PHP classes: `Environment::load()` and the render methods take names or
  `TemplateWrapper`s (checked against their environment, `TemplateWrapper::unwrap()`), `BlockChain` (Twig 3.31's block
  composition), macro namespaces (`TemplateWrapper::macro_namespace()`, `MacroNamespace::call()`/`has()`,
  `TwigMacro`), `CoreExtension::get_attribute()` and the other static helpers of `CoreExtension`, runtime loaders
  (`Environment::add_runtime_loader()`, `FactoryRuntimeLoader`), `Environment::reset_globals()` and
  `is_template_fresh()`, `SecurityChecker::new()` and its checks, `Sandbox::stream()`/`stream_block()`; in
  `twig::value`, `RecursiveArrayIterator` and objects of host classes extending `ArrayObject` or `ArrayIterator`.
- Per-render globals: `TemplateWrapper::with_globals(globals)` renders with `globals` set over the environment's
  globals, for one render only (`env.load("page")?.with_globals(context! { app => ... }).render(context)`): request
  data reaches everything the environment's globals reach (the page, its parents and blocks, includes, embeds, macros
  of any template, arrow functions, `with`, the block methods and `needs_context` callables), the context still wins
  over them, and neither the environment nor concurrent renders see them. A render that a Rust callable starts
  itself does not inherit them. Renders without them are unchanged.
- Typed filters, functions and tests: `TwigFilter::typed()`, `TwigFunction::typed()` and `TwigTest::typed()` make a
  callable of a Rust closure whose parameter types stand for PHP parameter types (`String`, `PhpString`, `i64`, `f64`,
  `bool`, `Array`, `Vec<Value>`, `ObjectRef`, `Value`, `Option<T>`; the `TypedArg` trait) and whose result is a value
  or a `Result` (`TypedReturn`); a closure may take the `Call` first. Arguments are converted as PHP converts those of
  a typed closure in coercive mode, with PHP's `TypeError`s and deprecations, and parameter types made of `int`,
  `float`, `bool` and `null` are safe from the sandbox's string-coercion checks, as Twig reflects them. The builders'
  `params()` names the template parameters and gives them defaults; `Environment::add_filter()`, `add_function()` and
  `add_test()` take the builders as they are; `CallableParameter::optional()` takes its default as
  `impl Into<ConstantValue>` (`optional("times", 1)`).
- Shorter paths: `Markup::html()` for trusted HTML; the loaders, `CallableParameter`, `Extension`, the debug, sandbox
  and string-loader extensions, `SecurityPolicy`, `ObjectBuilder`, `Object` and `PhpString` at the crate root (the
  module paths stay); `twig::prelude`; `Environment::add_extension()` takes an extension by value as well as an `Arc`.
- Node classes of extensions: token parsers can produce nodes and expressions of their own classes
  (`Node::custom()`, `Expr::custom()`) that compile themselves with `lltl::Compiler`, the counterpart of Twig's
  `Compiler` (children, output, context and locals, jumps, callables and Rust closures through `NodeRuntime`), and
  that the escaper, sandbox and optimizer treat as the core class they declare (filter, function, test, operator).
- `NOTICE` lists the third-party code and data in the package and their licences.
- Instruction fusion: when a unit is compiled, frequent instruction sequences become fused instructions
  (`lltl::Instr::CallStack`, `CallName`, `CopyName`, `StoreConst`, `GetAttrConst`, `BinaryConst`, `BinaryStore`,
  `NameBinaryStore`, `JumpIfCompare`) and constant array literals become constants; `Program::disassemble()` lists the fused code.
  `lltl::Instr` is `#[non_exhaustive]`.
- `twig::value`: `Array::edit()` (`ArrayEdit`), several writes to an array that is separated once;
  `Array::get_prepared_hinted()` and `insert_prepared_hinted()`, lookups that try a remembered position first, and
  `PreparedKey::hash()`. Array tables are `triomphe::Arc`s (a new dependency), whose uniqueness check
  before a write is a load.
- `auto_reload` works (it was stored but never read): with it (the default when `debug` is on, as in Twig), every load
  of a template by name checks the template against the time it was compiled (`Environment::is_template_fresh()`:
  the extensions' modification time and `Loader::is_fresh()`, a `stat` for a `FilesystemLoader`) and compiles a
  changed one again; cached template objects that hold on to a template compiled again (traits, a resolved parent)
  are constructed again, so edits of pages, layouts, includes, imported macros, `use`d and embedded templates show on
  the next render. Without it, loading is unchanged (no measurable cost on the render benchmarks). The guide's
  "Reloading templates" section covers what stays (held `TemplateWrapper`s, `FilesystemLoader`'s remembered lookups).
- Error reports: `{:#}` and `{:?}` of a `twig::Error` print the class and message, `--> name:line:column`, the source
  lines around the line with the line marked and a caret under the column, then the previous errors (PHP throwables'
  own previous errors included), so `fn main() -> twig::Result<()>` and `unwrap()` show where a template failed; `{}`
  stays Twig's `getMessage()` and `{:#?}` lists the fields. `{:#?}` of a `PhpError` prints the
  exceptions before it on one line. `Error::source_excerpt(radius)` returns the parts
  (`SourceExcerpt`: name, path, line, column, numbered lines) for error pages and logs, also without `debug`: the
  environment keeps the code of templates compiled without it for the excerpt, while their source context keeps
  Twig's empty code.
- `twig::value`: `Array` implements `Extend<(K, V)>` and `FromIterator<(K, V)>` for any `K: Into<ArrayKey>` and
  `V: Into<Value>` (`FromIterator` took `Value`s only), each pair written as `insert()` writes it: `page.extend(request)`
  merges two contexts with PHP's key normalisation, the last write winning.
- Stack safety: no template, template data or values the host builds overflow the native stack, in debug and release
  builds, on any thread, whatever the size of its stack. The parser, the node visitors, the code generator, the drop of
  syntax trees and programs, every template call of the VM (bodies, blocks, macros, includes, arrow functions), the
  recursive algorithms over values (comparisons, `var_dump`, `http_build_query`, serde, the drop of objects), the
  methods of objects and closures, the sandbox's check of printed values (arrays and `Traversable`s nested by templates
  or the host), the iterators `filter` returns for a `Traversable`, nested `__toString()` calls, chained loaders and
  the check of nested `embed` tags run on stack segments of 1 MiB allocated on the heap, and move to the next segment
  when less than 256 KiB of the current one is left (`twig::value::stack`). A thread keeps the segment it used last, so
  the first check of a render moves there in about 25 nanoseconds. The segments come from the `corosensei` crate, a new
  dependency, which switches stacks in inline assembly: no C compiler or assembler is needed for it. PCRE2 compiles
  patterns with the stack they need, up to 3 MiB (`(*sr:a){0,3000}` overflowed a thread). Nested arrays are freed in a loop where the stack is not known to have room; nested
  arrays sharing their tables, lineages of templates, nested block chains, chained loaders and chains of previous
  errors (`twig::Error`, `PhpError`, also cloned) are freed without recursing. `tests/stack.rs` and
  `tests/stack_runtime.rs` run deep cases on 1 MiB threads; `research/stack.md` has the stack each recursion takes per
  level and the cost of the checks.
- Where the target has no stack switching (wasm32, Windows on ARM, PowerPC, s390x, MIPS; `twig::value::stack::GROWS` is
  `false`) everything runs on the thread's own stack, and what nests too deep for 768 KiB of it ends with an error
  (`Maximum call stack size reached (twig-rs limit of targets without stack switching).`, or PHP's own where it has
  one): 180 nested `for` tags in release builds, 40 in debug builds. `twig::value::stack::with_stack_size` says how much
  stack a thread really has (`tests/stack_limit.rs`, and the guide's page on threads).
- PCRE2: a pattern that recurses and keeps much, such as `a(?R)?` with 600 times `b*` after it, crashed the process in the
  JIT code of PCRE2 10.44; it ends with `JIT stack limit exhausted` or matches.
- Time and memory linear in the size of a template wherever PHP's are: appending to and looking up the children of
  syntax tree containers, block, trait and template tables, embedded templates and loaded template instances are
  constant-time; the code generator compiles the argument nodes of calls (variadic ones included) instead of copies
  and keeps what each expression folds to; the parser restores its state after a discarded part (a `guard`'s unused
  branch) without copying it; comparisons of deep arrays check their recursion guards in a set; a chain of 16 `~` or
  more is joined at once when rendered instead of copying the string made so far at each level (PHP extends it in
  place). Inputs within every limit that took minutes or gigabytes (100,000 prints, 100,000 `elseif`, 9,000-operand
  `~` chains, nested arrays, calls and guards, 16,000 embeds) now take what PHP takes or less; `research/size.md` has the numbers and the costs that remain
  because Twig has them too, and `tests/scaling.rs` guards them. New API: `CallableArgumentsExtractor::
  extract_owned_arguments()`, `ast::Nodes::replace()` and `truncate()`.

### Documentation

- The crate documentation's front page is short (an example, the guide's pages, the modules grouped into everyday
  API, extending and internals, the cargo features), and the guide is the `twig::guide` module: one page per topic,
  every example a doctest (quick start with the settings for development, template data, Rust types as objects,
  autoescaping, extending Twig, loaders with embedded templates and reloading, the sandbox, templates from Rust,
  errors and PHP diagnostics, threads, how it works). New pages: what is included (Twig's core exactly; Symfony's
  and the Twig Extra bundles' functions are not, with the error a template gets and how to add simple versions;
  `dump()` needs `DebugExtension`), coming from PHP Twig, coming from minijinja or Tera, and editor tooling (Twig's
  editor plugins, language servers, formatters and linters, and a template check for CI). Twig's own documentation
  is linked as the syntax reference.
- The README starts with the pitch, the installation (with the C compiler, the first build's time and the binary
  size), a first template, templates on disk and struct data, then links to the syntax reference, the guide, the
  examples and the migration pages.
- Examples: `examples/README.md` indexes them; new `errors` (Twig's message, the report with the source lines,
  `source_excerpt()`), `dev_reload` (`auto_reload` with templates edited by the program), `embedded` (templates
  compiled in with `include_str!`), `symfony_shims` (a Symfony template with small `path()`, `url()`, `asset()`,
  `|trans`, `csrf_token()` and `app`) and `debug_dump` (`DebugExtension`); the others use the root re-exports, and
  `parse_nodes` runs without arguments.

### Changed

- Rust 2024 edition; the minimum supported Rust version is 1.88. Building needs no C
  compiler, unless the `true-twig` feature is on (PCRE2).
- The parser's nesting limit (`parser::DEFAULT_MAX_NESTING_LEVEL`) is 10,000 instead of 128 and also counts the
  levels of the trees the parser builds without recursion (chains of operators, filters, attributes, interpolations,
  the filters of `apply`), so that every template PHP compiles passes and the passes after the parser walk bounded
  trees.
- Limits PHP has, reproduced at the depths PHP reaches on the oracle: comparisons reaching the 34,662nd level of nested
  arrays (`===`: the 64,971st) throw `Maximum call stack size reached during comparison`, `json_encode` fails with
  `JSON_ERROR_DEPTH` for containers nested 22,611 deep whatever its `depth`, `url_encode` (`http_build_query`) throws
  `Maximum call stack size reached.` for tables nested 30,573 deep, `dump` (`var_dump`) prints `nesting level too
  deep` for the elements of arrays nested 52,070 deep, and the 9,453rd nested call of `__toString()` (a
  `__toString()` returning a `Stringable` object) throws PHP's `Maximum call stack size of 8339456 bytes ...
  reached. Infinite recursion?`, which each call below turns into a `TypeError`
  (`twig::value::object::MAX_TO_STRING_DEPTH`). Walks up a cycle of parents (`block('x') is defined`, and the lookups
  of macros: `m.nope()`, `m.nope is defined`, which looped forever) stop at `max_depth` instead of overflowing the
  stack. `max_depth` counts the units of the renders a render runs inside of on the same thread, so that a host
  callable rendering a template from inside a render cannot recurse without bound.
- A `__toString()` returning a `Stringable` object whose conversion throws fails with PHP's `TypeError`
  (`X::__toString(): Return value must be of type string, Y returned`, the exception as the previous one) instead of
  passing that exception on.
- `dump` (`var_dump`) and `url_encode` (`http_build_query`) fail with PHP's `Allowed memory size of 134217728 bytes
  exhausted` once their output passes 128 MiB (it grows with the square of the depth of nested arrays), as
  `sprintf`, `number_format`, `json_encode` and `range` already did.
- `ast::Expr` and `ast::Node` drop their children with stack growth, so they cannot be destructured by value any more:
  `Expr::into_kind()` and `Node::into_kind()` take them apart.
- Licensing: twig-rs remains BSD-3-Clause; the `license` field adds the licences of the code it ports (PHP License 3.01,
  Zend Engine License 2.00, MIT for timelib and others, see `NOTICE`).

### Removed

- The 0.1 API and the `little` crate it compiled templates with.
