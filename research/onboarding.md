# Onboarding and developer experience: twig-rs and the Rust template engines

Survey date: 2026-11-30. twig-rs at `aff6f7c` (master, version 0.2.0, unpublished). Scope: how a newcomer meets each
engine (README, docs.rs, book, examples, errors, tooling, feature flags, MSRV, performance and safety claims, migration
guides, community signals), a hands-on newcomer run of twig-rs, and what twig-rs should change before and after the
0.2.0 release.

Labels:

- VERIFIED: checked by running code here, by reading the cited source at the commit given, or from crates.io/GitHub
  API data fetched on 2026-11-30.
- UNVERIFIED: not checked; a hypothesis.

Method. crates.io data comes from `https://crates.io/api/v1/crates/<name>` (generic User-Agent). Each engine's
repository was shallow-cloned and read, not built or run (commits in the table below). "Downloads/month" is
crates.io's `recent_downloads` (the last 90 days) divided by 3. The docs.rs landing page of each crate is its
`lib.rs` crate documentation, which was read from the source at that commit. twig-rs was tried in a fresh cargo
project with a path dependency, on Windows 11, with Rust stable 1.100.0 and a 24-thread machine.

---

## 1. Summary

twig-rs's documentation is accurate and thorough: every guide example is a doctest, the examples run as the README
says, and the error messages are Twig's own, with "Did you mean" suggestions. The problems are where things are put
and three gaps that hit people on their first day:

1. **An error printed the usual Rust way is a struct dump with no source.** The README's own pattern,
   `fn main() -> twig::Result<()>`, prints
   `Error: Error { kind: Syntax, raw_message: "Unexpected \"}\".", line: 5, column: Some(19), source: Some("index.html"), previous: None, php: None }`.
   minijinja, Tera 2, handlebars and upon show the template line with a caret. twig-rs has the line, column and
   source, and can show them without touching `Display`, which has to stay Twig's `getMessage()`.
2. **Editing a template on disk does nothing until the process restarts**, even with `debug: true` (and so
   `auto_reload` on). VERIFIED below. PHP users never see this: with `cache => false` PHP compiles on every request,
   and with a cache, `auto_reload` recompiles changed templates. minijinja 3 reloads `path_loader` templates by
   default.
3. **A template copied from a Symfony app fails on its first non-core call**: `path()`, `asset()`, `|trans`,
   `{% trans %}`, `form_widget()`, `csrf_token()`, `dump()`, and the Twig Extra filters such as `format_date`,
   `html_classes` and `u`. The pitch says "templates work copy-pasted from PHP projects". That is true of Twig's core,
   but the docs never say where core ends. `dump()` needs `DebugExtension`, which neither the guide nor any example
   mentions.

Then the lesser items: the 8,000-word single-page guide, filters that take `&[Value]` instead of typed arguments,
and no web-framework example. Section 5 gives the prioritised list; section 4 has the walkthrough with every output
copied verbatim.

---

## 2. Comparison table

### 2.1 Community signals and declared policies (VERIFIED, crates.io and repositories on 2026-11-30)

| Engine | Kind | Latest release (date) | Downloads/month | Declared MSRV | Repo commit read |
|---|---|---|---|---|---|
| [minijinja](https://github.com/mitsuhiko/minijinja) | runtime, Jinja2 | 3.1.0 (2026-11-07) | ~5.8 M | 1.70 (`rust-version`) | `3fca7b7` 2026-11-29 |
| [Tera](https://github.com/Keats/tera) | runtime, Jinja2/Django-like | 2.4.0 (2026-09-11) | ~2.7 M | none declared | `4ad3cd3` 2026-11-26 |
| [Askama](https://github.com/askama-rs/askama) | compile-time derive, Jinja-like | 0.16.1 (2026-09-04) | ~6.4 M | 1.88 | `2187259` 2026-11-22 |
| [rinja](https://crates.io/crates/rinja) | merged back into Askama | 0.4.0+deprecated (2025-03-29) | ~0.1 M | 1.81 | (not cloned) |
| [handlebars-rust](https://github.com/sunng87/handlebars-rust) | runtime, Handlebars | 6.4.4 (2026-08-12) | ~6.4 M | 1.85; README policy: "track nightly and stable", bumps are patch releases | `52b4d5f` 2026-11-25 |
| [liquid-rust](https://github.com/cobalt-org/liquid-rust) | runtime, Shopify Liquid | 0.26.11 (2025-02-04) | ~0.67 M | 1.83 | `26b0c99` 2026-11-12 |
| [Sailfish](https://github.com/rust-sailfish/sailfish) | compile-time derive, EJS-like | 0.11.9 (2026-10-26) | ~40 k | none in Cargo.toml; README: "Works on Rust 1.89 or later" | `efcd80a` 2026-10-26 |
| [Maud](https://github.com/lambda-fairy/maud) | compile-time `html!` macro | 0.27.0 (2025-02-02) | ~1.0 M | none declared | `b95c849` 2026-11-15 |
| [upon](https://github.com/rossmacarthur/upon) | runtime, minimal | 0.11.0 (2026-07-25) | ~45 k | 1.66; README: "will only ever be increased in a breaking release" | `9361a3d` 2026-07-25 |
| twig (crates.io today) | 2015 work in progress | 0.1.0 (2015-11-19) | 16 in 90 days | — | — |
| twig-rs 0.2.0 | runtime, exact PHP Twig 3.31.1 | unpublished | — | 1.88; needs a C compiler | `aff6f7c` |

### 2.2 Onboarding and developer experience

| Engine | README first screen | Docs structure | Examples | Errors shown to users | Editor/tooling story | Safety |
|---|---|---|---|---|---|---|
| minijinja | Logo, one-line pitch, `cargo tree` showing no dependencies, CLI one-liner, playground link, 5-line hello world | docs.rs landing (~200 lines) with a "Learn more" map; template syntax in the `minijinja::syntax` module; `COMPATIBILITY.md` (vs Jinja2), `UPDATING.md` (2→3) | 41 runnable crates, indexed in `examples/README.md` (actix, autoreload, embedding, error, custom loader, dynamic objects, build script, ...) | `{err:#}` (and `Debug`, so `unwrap()` too) adds a framed snippet with a caret, the error chain, and the referenced variables (debug mode on in debug builds) | README: stays close to Jinja2 "to leverage an already existing ecosystem of editor integrations"; syntect highlighting example | autoescape by extension (`.html`, `.htm`, `.xml`; JSON for `.json`/`.js`/`.yaml` with a feature); `fuel` feature limits untrusted templates |
| Tera 2 | 29-line README: a template snippet and links to the site and to `MIGRATION.md` | A single-page site (keats.github.io/tera): Getting started, API, Template syntax, Built-ins | `basic/`, `dashboard`, `teams`, `big_table` | rustc-style reports: `error: ...`, ` --> file:line:col`, the line, `^^^` under the span, plus notes ("the for loop starts here") | none in the docs | autoescape for `.html`, `.htm`, `.xml`, HTML only, documented as not contextual |
| Askama | Badges, book and playground links, feature bullets, `cargo add` plus a 15-line derive example | mdBook at askama.rs: Creating templates, Runtime values, Debugging, Configuration, Syntax, Opt-in features, Filters, **Web frameworks**, **Editor support**, Performance, **Upgrading** (every version, including rinja to askama) | actix, axum, poem, rocket, warp apps, a custom escaper | compile errors that point into the template (` --> <source attribute>:1:1` plus the Rust span); `print = "ast"/"code"` dumps the generated code | book page lists tree-sitter-askama, a JetBrains plugin and djLint's `askama` profile; "treat your templates as Jinja" | compile-time types; escaping by extension |
| handlebars-rust | Badges, a 15-line quick start, an annotated list of examples, web playground | docs.rs landing with Features, Limitations ("Compatibility with original JavaScript version"), Usage | 10 examples, including `dev_mode` (edit templates without restarting) and `error` | `Template error: ...`, ` --> Template error in "name":line:col`, numbered lines with a `^` marker, `= reason: ...` | none; points to handlebarsjs.com for the language | `{{x}}` escaped by default; strict mode |
| liquid-rust | Goal 1: "Conformant. Incompatibilities with strict shopify/liquid are bugs to be fixed"; `cargo add`, 10-line example, link to Liquid's syntax docs | docs.rs plus the README | none at the top level | `liquid: <msg>` with `from: <tag>` and `with: key=value` trace lines | none | no autoescape (Liquid semantics) |
| Sailfish | Logo, links (guide, API, examples), features including "Syntax highlighting support (vscode, vim)", a derive example | mkdocs user guide: Installation, Getting started, Configuration, Syntax | 3 (simple, include, actix) | compile-time | ships VS Code, Vim and tree-sitter grammars in `syntax/` | `<%= %>` escapes, `<%- %>` raw |
| Maud | 20 lines: pitch and links to the book, API docs and changelog | Book (maud.lambda.xyz): getting started, syntax chapters, render trait, web frameworks, FAQ | none in the repository (the book is the examples) | Rust compiler errors (it is a macro) | Rust tooling applies | escapes by default, `PreEscaped` |
| upon | Table of contents, overview, MSRV policy, step-by-step getting started | README generated from the crate docs; `syntax`, `functions` and `fmt` modules | 7 (custom syntax, serde, functions, ...) | "Pretty error messages when displayed using `{:#}`" | none | no HTML escaping by default (format-agnostic) |
| **twig-rs** | Pitch with exact versions, a 20-line inheritance example, then host objects, then errors; install comes after Status | Single crate-docs page: 1,300-line `lib.rs`, rendered as ~8,060 words; 15 public modules; `reference/deviations.md` | 10 runnable, listed in the README | `Display` is Twig's `getMessage()`; `Debug` is a struct dump; no snippet anywhere | none mentioned | autoescape `html` by default plus every Twig strategy; Twig's sandbox (`Sandbox`, strict `SecurityPolicy`); stack-overflow-proof |

Playgrounds and CLIs: minijinja (WASM playground, `minijinja-cli`), Askama (play.askama.rs), and handlebars (GitHub
Pages playground that renders with both handlebars-rust and handlebars.js). twig-rs has neither.

---

## 3. What each engine does well that twig-rs could adopt

**minijinja**

- An error with debug info prints a source frame for `{err:#}` **and for `Debug`**. The source says why: "because of
  how commonly errors are just unwrapped" (`minijinja/src/error.rs`, the `Debug` impl). Plain `{err}` stays one line.
  That is the model twig-rs needs: `Display` stays Twig's exact message and the other two get the frame.
  Sample output: [examples/error/README.md](https://github.com/mitsuhiko/minijinja/tree/main/examples/error).
- Auto-reload is built into `path_loader` and on by default; the docs suggest
  `env.set_auto_reload(cfg!(debug_assertions))` for production (`Environment::set_auto_reload`).
- The docs.rs landing page is short and ends with "Learn more", a map to the modules. Syntax reference lives in its
  own module.
- [COMPATIBILITY.md](https://github.com/mitsuhiko/minijinja/blob/main/COMPATIBILITY.md) lists the differences from
  Jinja2 by area, for Jinja users. twig-rs's `reference/deviations.md` does this job for PHP internals, but nothing
  covers the user-facing gaps (Symfony and Twig Extra functions).
- [examples/README.md](https://github.com/mitsuhiko/minijinja/blob/main/examples/README.md) indexes 41 small programs
  by task: autoreload, embedding, error, actix, custom loader, merge context, undefined tracking.
- Filters are plain Rust functions with typed arguments: `env.add_filter("repeat", str::repeat)`.

**Tera 2**

- rustc-style error reports with a span and secondary notes (`tera/src/reporting.rs`; snapshots in
  `tera/src/snapshot_tests/snapshots/`), for example:

  ```text
  error: Blocks cannot be written inside a for loop.
   --> block_in_for_tag.txt:2:4
    |
  2 | {% block popup -%} hello {%- endblock %}
    |    ^^^^^

  note: the for loop starts here block_in_for_tag.txt:1:4
  ```
- Filter arguments come out typed, with automatic errors: `fn upper(val: &str, _: Kwargs, _: &State) -> String`
  and `kwargs.must_get::<&str>("pat")?`.
- [MIGRATION.md](https://github.com/Keats/tera/blob/master/MIGRATION.md) is linked from the README's first line.

**Askama**

- The book has pages twig-rs lacks entirely: [Web frameworks](https://askama.rs/) (actix, axum, poem, rocket, warp,
  with matching examples), **Editor support** (it ships nothing, lists community projects, and says "treating your
  templates as Jinja gets you most of the way"), and **Upgrading** (one section per version).
- An online playground.

**handlebars-rust**

- The README sends readers to the upstream language docs ("If you are not familiar with handlebars language syntax,
  it is recommended to walk through their introduction first"). twig-rs is exact, so it can do this with even more
  confidence for twig.symfony.com.
- The playground renders with both handlebars-rust and handlebars.js. A twig-rs playground could show the output
  next to PHP Twig's: the strongest possible demonstration of exactness (oracle results could be precomputed).
- A `dev_mode` example: edit templates without restarting the server.
- A stated MSRV policy.

**liquid-rust**

- The conformance goal is stated the way twig-rs states it ("Incompatibilities with strict shopify/liquid are bugs to
  be fixed"), followed at once by `cargo add` and a 10-line example. Proof that a conformance pitch and a short first
  screen can go together.
- `#[derive(ObjectView, ValueView)]` exposes Rust structs.

**Sailfish**

- "Syntax highlighting support (vscode, vim)" as a README feature. For twig-rs the editor support already exists,
  because Twig's ecosystem is large (section 5.6). It only needs to be said.

**Maud**

- A short README that sends everything to a book with a "web frameworks" chapter.

**upon**

- README generated from the crate docs (cargo-onedoc), so the two cannot drift. twig-rs runs its README as doctests,
  which covers half of this.
- Pretty errors under `{:#}`, advertised as a feature.
- A one-sentence MSRV policy.

---

## 4. Newcomer walkthrough of twig-rs (VERIFIED, 2026-11-30)

### 4.1 First render

1. `cargo new hello-twig`, then `twig = { path = "C:/Users/Nerijus/dev/twig-rs" }`. The README's install section
   uses `twig = { git = "https://github.com/Nercury/twig-rs" }` until 0.2.0 is published. The git dependency
   downloads the repository: a 28 MiB pack, and a 170 MB working tree including tests and research data.
2. Pasted the README's first example unchanged, plus a `println!`. Cold `cargo +stable build`: **1 min 22 s** (debug,
   24 threads, 27 crates in the tree, PCRE2 compiled from C). Rebuild after editing `main.rs`: 1.6 s. Debug binary
   12.8 MB, release binary **7.5 MB** for hello world (timezonedb, Unicode, charset tables and PCRE2 are linked in).
3. Output: `<h1>Hello &lt;world&gt;!</h1><ul><li>A</li><li>B</li></ul>`. The example worked first time.

Time to first render: about 2 minutes, almost all of it the cold build. The README says a C compiler is needed but
not how long the first build takes.

### 4.2 A syntax error, the way the README's examples propagate it

Template `index.html` with `{{ item|upper }` on line 5, `main` returning `twig::Result<()>` (the README's pattern).
The terminal shows, verbatim:

```text
Error: Error { kind: Syntax, raw_message: "Unexpected \"}\".", line: 5, column: Some(19), source: Some("index.html"), previous: None, php: None }
```

`Display` (`{e}`) of the same kind of error, with `strict_variables` off and then on (each case is a separate
template):

```text
Unexpected "}" in "syntax_brace.html" at line 3 column 19.
Unknown "uper" filter. Did you mean "upper" in "unknown_filter.html" at line 1?
Unknown "fore" tag. Did you mean "for" in "unknown_tag.html" at line 1?
Unexpected end of template in "unclosed_block.html" at line 3.
Template "missing.html" is not defined in "bad_extends.html" at line 1.
```

The order "Did you mean "upper" in "x" at line 1?" is Twig's: `updateRepr()` inserts the location before the final
`?`. It is correct, but it reads oddly to non-PHP users.

### 4.3 Runtime errors

```text
# strict_variables: false (Twig's default): `Hello\n{{ user.name }}` renders "Hello\n", no error
# strict_variables: true:
Variable "user" does not exist in "undefined_var_strict.html" at line 2.
Impossible to access an attribute ("first") on a string variable ("<world>") in "attr_on_string.html" at line 1.

An exception has been thrown during the rendering of a template ("Division by zero") in "div_zero.html" at line 1.
caused by: DivisionByZeroError: Division by zero

An exception has been thrown during the rendering of a template ("Failed to parse time string (not a date) at position 0 (n): The timezone could not be found in the database") in "bad_date.html" at line 1.
caused by: DateMalformedStringException: Failed to parse time string (not a date) at position 0 (n): The timezone could not be found in the database
```

`Debug` of the division error:

```text
Error { kind: Runtime, raw_message: "An exception has been thrown during the rendering of a template (\"Division by zero\").", line: 1, column: None, source: Some("div_zero.html"), previous: Some(PhpError { class: "DivisionByZeroError", message: b"Division by zero" }), php: None }
```

`message: b"Division by zero"` shows PHP's byte strings leaking into `Debug`. Errors from `render_string` name the
template `__string_template__<md5>`, as in Twig:
`Unknown "path" function in "__string_template__24d09c303e5694fccd1ce2eea326a2c6" at line 1.`

### 4.4 A Symfony template pasted in

With `debug: true` and core extensions only:

```text
{{ path('home') }}            => Unknown "path" function in "__string_template__…" at line 1.
{{ asset('app.css') }}        => Unknown "asset" function ...
{{ 'hello'|trans }}           => Unknown "trans" filter ...
{% trans %}hi{% endtrans %}   => Unknown "trans" tag ...
{{ form_widget(form) }}       => Unknown "form_widget" function ...
{{ csrf_token('x') }}         => Unknown "csrf_token" function ...
{{ 'now'|format_date }}       => Unknown "format_date" filter ...
{{ html_classes('a') }}       => Unknown "html_classes" function ...
{{ dump(1) }}                 => Unknown "dump" function ...
{{ 'a'|u.upper }}             => Unknown "u" filter. Did you mean "round", "upper", "column", "reduce", "shuffle", "default", "url_encode", "number_format" in "…" at line 1?
{{ app.user }}                => OK ""   (Symfony's `app` global is missing; non-strict prints nothing)
```

All of this is correct Twig behaviour: these come from Symfony's TwigBridge and from twig/extra-bundle, not from
Twig. But neither the README nor the guide says that the host has to provide them. `dump()` works after
`env.add_extension(Arc::new(twig::extension::DebugExtension::new()))?`, which appears in no example or guide section
(VERIFIED: it then prints PHP's `var_dump` output).

### 4.5 Editing a template while the program runs

`FilesystemLoader::new(["templates"])`, `EnvironmentOptions { debug: true, .. }`. Render, rewrite the file 1.1 s
later, render again:

```text
version one: a
auto_reload=true
version one: a
```

The `auto_reload` option exists, follows `debug` as in Twig, and reports `true`, yet it has no effect.
`Environment::is_template_fresh` says so ("The environment keeps its compiled templates in memory and does not ask
this itself"). No method clears the compiled templates either: the public methods of `Environment` include
`set_loader` but nothing like `clear_cache`. `reference/deviations.md` does not list this.

### 4.6 A custom filter, the way a minijinja or Tera user writes it first

```rust
env.add_filter("shout", |s: String| s.to_uppercase() + "!");
```

```text
error[E0061]: this method takes 1 argument but 2 arguments were supplied
   --> src\main.rs:7:9
    |
  7 |     env.add_filter("shout", |s: String| s.to_uppercase() + "!");
    |         ^^^^^^^^^^ -------  ---------------------------------- unexpected argument #2 of type `{closure@src\main.rs:7:29: 7:40}`
    |                    |
    |                    expected `TwigFilter`, found `&str`
```

What works, following the guide:

```rust
use twig::value::convert;
use twig::{Environment, TwigFilter, context};

env.add_filter(
    TwigFilter::from_fn("shout", [], |call, args| {
        let s = convert::to_string(&args[0], call.diagnostics())?;
        Ok(s.to_string_lossy().to_uppercase() + "!")
    })
    .build(),
)?;
```

Five concepts are needed for a one-line filter: `TwigFilter::from_fn`, the parameter list, `&[Value]` indexing,
`convert::to_string` with `call.diagnostics()`, and `PhpString::to_string_lossy`. The guide's own example uses
`let [input, times] = args else { unreachable!(...) };`.

### 4.7 Friction points, in the order a newcomer meets them

| # | Friction | Where | Severity |
|---|---|---|---|
| F1 | `main() -> twig::Result<()>` and `.unwrap()` print a `Debug` struct dump with no template excerpt; the column is known but `Display` shows it only for lexer errors | `src/error.rs` `impl Debug` | high |
| F2 | Changed templates are never picked up in a running process; `auto_reload`/`debug` look as if they should do it | `runtime/environment.rs` | high |
| F3 | Nothing says which functions, filters and tags are core and which come from Symfony or Twig Extra; copied Symfony templates fail on `path`, `asset`, `trans`, `form_*`, `dump` | README, guide | high |
| F4 | `dump()` needs `DebugExtension`, which no example or guide section mentions | guide, examples | medium |
| F5 | Typed closures cannot be used as filters or functions; values arrive as `&[Value]` and must be converted with PHP's conversion functions and a diagnostics sink | `extension::callable` | medium |
| F6 | The guide is one ~8,060-word page; the template syntax reference (twig.symfony.com) is never linked as such (the only Twig doc link in the guide is the sandbox page) | `src/lib.rs` | medium |
| F7 | The first README example is a 20-line inheritance demo inside string literals with `\` line continuations; installation is the third section, after Status | README | medium |
| F8 | No web-framework example (axum, actix) showing a shared `Environment`, an HTML response and a 500 page for template errors | examples | medium |
| F9 | Struct data: without the non-default `serde` feature, a newcomer must rebuild data with nested `context!` or write `Object`s | features | medium |
| F10 | `strict_variables` defaults to false (Twig's default), so typos render as empty strings; the guide does not recommend turning it on in development as Symfony does (`strict_variables: '%kernel.debug%'`) | guide | low-medium |
| F11 | `Markup::new_value(PhpString::from("<i>safe</i>"), "UTF-8")` is how to pass trusted HTML: a PHP-shaped constructor for a common need | `runtime::markup` | low |
| F12 | Paths: `twig::value::object::ObjectBuilder`, `twig::extension::DebugExtension`, `Arc::new(...)` for extensions; no prelude | re-exports | low |
| F13 | The cold build takes ~1.5 minutes and the release hello world is 7.5 MB; neither is said up front | README | low |
| F14 | 15 public modules on the docs landing page (`ast`, `lexer`, `lltl`, `vm`, `visitor`, `token_parser`, ...); a newcomer cannot tell which they need | docs.rs sidebar | low |
| F15 | PHP byte strings leak into `Debug` (`message: b"Division by zero"`) | `twig-value` `PhpError` | low |

What already works well and should be kept: every guide example is a doctest; the README examples are doctests
(`ReadmeDoctests`); examples are commented and print their errors (`filesystem` prints Twig's loader errors); error
classes are exact (`class_name()` gives `Twig\Error\SyntaxError`); suggestions come from `addSuggestions()`;
`Environment` needs no `mut` and is `Clone + Send + Sync`; the guide's sections on autoescaping, the sandbox and
thread safety are clear and compact.

---

## 5. Recommendations, in priority order

P0 means before or with the 0.2.0 announcement, P1 soon after, P2 when there is time. None of these changes template
output or `Display` of errors.

### 5.1 Error presentation (P0)

**R1. Show a source frame under `{:#}` and in `Debug`; keep `Display` exact.** Every error already carries
`source_context()` (code and name), `template_line()` and, for lexer errors, `template_column()`. Proposed output for
the case in 4.2:

```text
Twig\Error\SyntaxError: Unexpected "}" in "index.html" at line 5 column 19.
 --> index.html:5:19
  |
4 | {% for item in items %}
5 | <li>{{ item|upper }</li>
  |                   ^
6 | {% endfor %}
caused by: ...            (for each previous error)
```

- Plain `{e}` stays byte-for-byte Twig's `getMessage()`; the oracle tests already compare that.
- `Debug` changes from the struct dump to this report, as minijinja does. That fixes `main() -> Result`, `unwrap()`,
  `expect()` and `anyhow` at once. Callers who need the fields still have the accessors. Trade-off: `Debug` is no
  longer a field dump, so keep the struct form under `{:#?}` if anyone relies on it.
- Without a column, mark the whole line (`>` in the gutter, as minijinja does).
- Optionally add `Error::report()` returning a `Display` value, for use in HTML error pages.
- Risk: a template line that contains invalid UTF-8 or is very long. Print it lossily and cut it at about 120
  columns around the column.
- Do not take a dependency (miette, ariadne) for this: 60 lines of code, as in handlebars' `template_segment` and
  Tera's `reporting.rs`.

**R2. Show the error chain by default.** In the frame above, append `caused by: DivisionByZeroError: Division by
zero` lines. `std::error::Error::source` already returns them.

**R3. Add an `error` example** (`examples/errors.rs`) that renders a syntax error, a strict-variables error and a
wrapped PHP exception, and prints `{e}`, `{e:#}` and the `kind()`/`class_name()` matching a web handler would do.

### 5.2 Development loop (P0 or P1)

**R4. Make `auto_reload` work for templates the environment compiled.** Twig's `loadTemplate()` with a cache checks
`$this->isAutoReload() && !$this->isTemplateFresh($name, $time)` before reusing compiled code. Doing the same in
memory (remember each template's compile time and call `Loader::is_fresh` when `auto_reload` is on) follows Twig's
own semantics, so it is not a deviation. It is off unless `debug` or `auto_reload` is set, so production pays
nothing.

- Trade-off: one `stat` per template load in debug, and compiled templates must be replaceable, which matters for
  `TemplateWrapper`s that are still alive. Old wrappers keep their old program, which is fine.
- Fallback if R4 is not done before 0.2.0: document the limitation in the guide and in `deviations.md`, add
  `Environment::clear_compiled()` (or tell people to build a new `Environment` per request in development), and
  add a `dev_reload` example as handlebars does.

**R5. Recommend development settings in the guide**: `debug: true`, `strict_variables: true` (Symfony does this in
debug), `DiagnosticsPolicy::Collect` or `Error` so warnings such as "Array to string conversion" show up, and
`DebugExtension` for `dump()`. One code block under Quick start.

### 5.3 README first screen (P0)

**R6. Reorder and shorten the top.** Proposed order:

1. One sentence of pitch (keep "exactly like Twig 3.31.1 on PHP 8.5.13"), then one sentence on what you get (output
   bytes, error messages, autoescaping, sandbox), with a link to the compatibility table further down.
2. **Install**: `cargo add twig` (once published), with one line naming the `serde` feature and saying a C
   compiler is needed.
3. **A 6-line first example**: one template, `context!`, `render`, `println!`. Move the inheritance demo to the
   second example.
4. A templates-on-disk example (`FilesystemLoader`), since that is what real apps do.
5. A serde struct example, which is the common data path in Rust.
6. Links: guide (docs.rs), "Coming from PHP Twig", "Coming from minijinja/Tera", examples index, Twig's template
   documentation for syntax, editor support.
7. Then Status, Compatibility, Performance, Layout, Contributing, Licence, as now.

Keep the three doctested examples, so the README stays honest, but move the host-objects and error examples below
the fold.

**R7. State the costs up front** in Installation: the C compiler, the first build (~1.5 min debug on a 24-thread
machine here), and the release binary size (~7.5 MB for hello world, mostly data tables). Being honest about this
avoids surprise; minijinja leads with "minimal dependencies" because it can.

### 5.4 Guide structure (P1)

**R8. Split the 8,000-word landing page.** Keep the docs.rs front page to about one screen: pitch, quick start,
links to the other pages, feature flags. Move each section into a documentation-only module, for example
`twig::guide::{data, objects, autoescaping, extending, loaders, sandbox, host_api, errors, threads, internals}`,
each still doctested, or into an mdBook if a website is wanted later.

- Trade-off: a `guide` module shows up in the API listing. Askama and Maud use books instead, but a book means
  hosting and a second build. The module route keeps doctests and docs.rs hosting for free.
- Group the modules on the landing page under three headings: "Everyday API" (`Environment`, `loader`, `context!`,
  `Value`, `Error`), "Extending" (`extension`, `token_parser`, `ast`, `lltl::Compiler`), and "Internals" (`lexer`,
  `parser`, `visitor`, `vm`). That addresses F14 without hiding anything.

**R9. Link Twig's own documentation as the syntax reference.** Because twig-rs is exact, "Twig for Template
Designers" (`https://twig.symfony.com/doc/3.x/templates.html`) and the filter, function, tag and test indexes are
its syntax documentation. Say so once at the top of the guide and the README, as handlebars-rust does for
handlebarsjs.com. No other engine here can make that claim this strongly.

**R10. Add a "What is not included" page**, the user-facing counterpart of `deviations.md`. It should cover Symfony
TwigBridge (`path`, `url`, `asset`, `trans`/`{% trans %}`, `form_*`, `csrf_token`, `is_granted`, the `app` global),
the Twig Extra bundles (intl `format_*`, `markdown_to_html`, `html_classes`, `inline_css`, `u`/string, cache, cssinliner,
inky), PHP callables by name (`'strtoupper'`), and the `cache` option. For each, give the line of Rust that
provides it (an `add_function` stub, or the extension it would live in).

### 5.5 Examples (P1)

Keep the current ten; they are good. Add, in this order:

| New example | What it shows | Why |
|---|---|---|
| `errors` | R3 | F1 |
| `axum` (separate example crate, to keep tokio and axum out of twig's dev-dependencies) | a shared `Environment` in state, `Html` response, `FilesystemLoader`, template errors as a 500 page with the R1 frame in debug | F8; Askama and minijinja both show this |
| `dev_reload` | R4 | F2 |
| `symfony_shims` | `path()`, `asset()` and `|trans` as small host functions, `app` as a global object, so a copied Symfony template renders | F3; the "copy-paste" promise made concrete |
| `embedded` | `ArrayLoader` filled from `include_str!` or `include_dir`-style tables for single-binary deploys | minijinja-embed covers this need |
| `debug_dump` | `DebugExtension` and `dump()` | F4 |

Add an `examples/README.md` index grouped by task, like minijinja's. Rewrite `serde_context` to be the README's
struct example (one struct, a `Vec` of structs, `to_context`).

### 5.6 Tooling: recommend what exists (P0, documentation only)

Twig's editor ecosystem is mature, and twig-rs templates are Twig templates, so twig-rs should ship no plugin and
should point to these instead (VERIFIED on GitHub 2026-11-30: all active, last pushes in 2026):

- Editors and LSP: PhpStorm (built-in Twig support), VS Code [Twiggy](https://github.com/moetelo/twiggy) (VS Code and
  Neovim, LSP), [Modern Twig](https://marketplace.visualstudio.com/items?itemName=Stanislav.vscode-twig),
  [Twig Language 2](https://github.com/mblode/vscode-twig-language-2), the
  [Twig Language Server](https://github.com/kaermorchen/twig-language-server), and
  [tree-sitter-twig](https://github.com/gbprod/tree-sitter-twig) for Neovim, Helix and Zed. Twig's own list is in the
  "Third-party Integrations" section of `templates.html`.
- Formatters and linters: [djLint](https://github.com/djlint/djLint) (`--profile=twig`, also an LSP),
  [prettier-plugin-twig](https://github.com/zackad/prettier-plugin-twig),
  [ludtwig](https://github.com/MalteJanz/ludtwig) (written in Rust), and
  [Twig-CS-Fixer](https://github.com/VincentLanglet/Twig-CS-Fixer) and [twigcs](https://github.com/friendsoftwig/twigcs)
  (these two need PHP).
- Caveat to state: Symfony-aware completions (routes, translations) in PhpStorm's Symfony plugin and in Twiggy assume
  a PHP project. Plain highlighting and formatting work anywhere.

Put this on an "Editor support" page (Askama's page is the model) and add one line to the README.

**R11 (P2). A `twig lint` command or a lint helper.** Symfony has `lint:twig`. A small binary or
`Environment::compile_all(names)` that loads every template (`FilesystemLoader` plus a directory walk) and prints
R1 frames would serve CI. Risk: Twig's loader cannot list templates, so the walk has to be twig-rs's own code; keep
it outside the exact-Twig API surface (an example, or a `twig-cli` crate).

**R12 (P2). A playground comparing twig-rs's output with PHP Twig's**, following handlebars-rust. A WASM build needs
PCRE2 compiled for wasm32 (UNVERIFIED that the `cc` build works for that target). Precomputed oracle outputs for a set
of sample templates would also work.

### 5.7 API ergonomics that block onboarding (P1)

**R13. Typed filters and functions** next to `from_fn`. For example `TwigFilter::typed("shout", |s: String, times:
Option<i64>| ...)`, where each Rust type stands for a PHP parameter type (`string`, `int`, `float`, `bool`, `array`,
`?T` for `Option`, `Value` for untyped). The conversions then are exactly PHP's coercion of typed closure parameters
in non-strict mode, with PHP's `TypeError` messages, so the semantics stay PHP's and only the boilerplate goes.

- Trade-off: a family of `Fn` traits for arities (as in minijinja's `Function`) and a decision on how named
  parameters are declared (`[CallableParameter]` stays the source of names and defaults).
- This is the single change that most shortens the "Extending" section.

**R14. A safe-HTML shortcut**: `Markup::html("<i>safe</i>")` (UTF-8 assumed) or `Value::markup(...)`.

**R15. Re-exports**: `twig::{ArrayLoader, FilesystemLoader, ObjectBuilder, DebugExtension}` at the root (keeping the
module paths), and `add_extension` accepting `impl Extension` as well as `Arc<dyn Extension>`, if the trait allows
it. Optionally a `twig::prelude`. Low cost, small gain.

**R16. Consider making `serde` a default feature.** Most Rust web applications already depend on serde, and struct
data is the first thing people try. Trade-off: it adds serde to builds that do not want it. Tera depends on serde
unconditionally; minijinja makes it optional. If it stays opt-in, the README's struct example must show the
`features = ["serde"]` line next to it.

**R17 (P2). `Debug` for `PhpError` should print strings, not byte literals** (`message: "Division by zero"`, lossy).

Not recommended now: a derive macro for `Object`. serde covers data, and `ObjectBuilder` covers objects with
methods; the product plan's "once someone needs one" is right.

### 5.8 "Coming from PHP Twig" page (P0, content outline)

A table mapping PHP to Rust:

| PHP Twig | twig-rs |
|---|---|
| `new Environment($loader, ['debug' => true, 'strict_variables' => true])` | `Environment::with_options(loader, EnvironmentOptions { debug: true, strict_variables: true, ..Default::default() })` |
| `new FilesystemLoader('templates')`, `->addPath($path, 'admin')` | `FilesystemLoader::new(["templates"])?`, `.add_path(path, "admin")?` (same argument order) |
| `new ArrayLoader([...])` | `ArrayLoader::new([("name", "source"), ...])` |
| `$twig->render('x.twig', ['a' => 1])` | `env.render("x.twig", context! { a => 1 })?` |
| `'cache' => '/path'` | none; templates compile once per `Environment`, in memory, 10-12x faster than PHP (`research/benchmarks`) |
| `'auto_reload'` | see R4 (currently no effect) |
| `$twig->addExtension(new DebugExtension())` | `env.add_extension(Arc::new(DebugExtension::new()))?` |
| `new TwigFilter('x', fn ($s) => ...)` | `TwigFilter::from_fn("x", [...], \|call, args\| ...)` (R13 for a typed form) |
| a PHP class with getters | `ObjectBuilder` or an `Object` implementation; `user.name` finds `getName()` as in PHP |
| `Twig\Error\SyntaxError` and friends | `ErrorKind::Syntax`, ...; `class_name()` gives the PHP class name; messages identical |
| `Markup` | `Markup::new_value` (R14) |
| `SandboxExtension`, `SecurityPolicy` | `Sandbox` plus a strict `SecurityPolicy` (Twig 3.29's model) |
| Symfony helpers (`path`, `asset`, `trans`, `form_*`, `app`) | not included: provide them as functions and globals (R10, `symfony_shims` example) |

Also: what "exact" covers and what it does not (link `deviations.md`), and how to report a mismatch (a template, its
data, PHP's output: the oracle reproduces it).

### 5.9 "Coming from minijinja or Tera" page (P1, content outline)

- Syntax is close to Jinja but not the same: `~` concatenates; tests use `is`, as in Jinja; there are no Python
  methods (`x.items()`), as in minijinja; `loop` has no `cycle()` method (Twig has a `cycle()` function); macros are
  called through an imported namespace (`{% import "forms.html" as forms %}`, `_self` for the same template); there
  is `{% apply %}` instead of `{% filter %}`; there are `?:` and `??`; variable scoping in loops and blocks differs
  in details. Link Twig's syntax pages.
- Undefined variables: Twig's default prints nothing for a missing variable (minijinja's lenient default is
  similar), and `strict_variables` errors (as Tera 2 does by default).
- Autoescaping: on for every template (`html`) unless `autoescape: "name"` picks a strategy by extension. minijinja
  and Tera decide by extension by default. Twig also has `js`, `css`, `url` and `html_attr` strategies.
- Data: `context!` mirrors minijinja's macro; `to_context(&struct)` corresponds to `Context::from_serialize` and
  minijinja's `Value::from_serialize`. Values are PHP values: integer vs float formatting and `"1"` keys becoming
  `1` follow PHP.
- API mapping: `Environment::render(name, ctx)` instead of `get_template(name)?.render(ctx)`; no `add_template`
  (use `ArrayLoader`); `add_filter` takes a `TwigFilter` (R13).
- Why choose twig-rs: you have Twig templates or Twig-trained designers, you need the sandbox, or you need PHP's
  exact output during a migration. Why not: Jinja templates already, smallest builds (minijinja has no default
  dependencies), or compile-time checking (Askama).

### 5.10 Smaller items (P2)

- An MSRV policy sentence (upon and handlebars both state one), for example "raised only in minor releases before
  1.0".
- A short "Feature flags" section on the docs.rs front page (`serde`, `glibc-iconv` and its licence). Today it sits
  inside the Compatibility section; docs.rs already builds with `serde` (`[package.metadata.docs.rs]`).
- `Cargo.toml` `include` already ships `examples/**`, so `cargo run --example` works from the published crate's
  sources. Keep it.
- Consider cutting the README's charset paragraph down to one line with a link: today it is the longest section in
  the README and is of interest to few users.

---

## 6. Open and unverified items

- UNVERIFIED: build times and binary sizes of the other engines; none were built here, by design. Claims such as
  minijinja's "minimal dependencies" come from its README (`cargo tree` shows none for the default build).
- UNVERIFIED: whether PCRE2's `cc` build supports `wasm32-unknown-unknown` (needed for R12).
- UNVERIFIED: the docs.rs pages were not fetched; their content is the `lib.rs` crate documentation read at the
  commits in 2.1, which docs.rs renders for the matching release (minijinja 3.1.0 and handlebars 6.4.4 match their
  HEAD `Cargo.toml` versions; the others may have unreleased changes on HEAD).
- Download figures are 90-day totals divided by 3 and include CI and transitive downloads (handlebars and Askama are
  pulled in by popular tools), so they show reach, not direct users.
- R4's interaction with `TemplateWrapper` identity checks (`is_owned_by`) and with block chains built before a
  reload needs a design pass.

## Appendix: artefacts

Scratch directory (not kept): `C:\Users\Nerijus\AppData\Local\Temp\claude\9d22e885bc1b286d\522784bd-0862-49df-8e77-5a22590450a5\scratchpad\`

- `cratesio/*.json`: crates.io API responses; `scripts/crates.py`: the summary.
- `engines/<name>/repo`: shallow clones at the commits in 2.1.
- `newcomer/hello-twig`: the walkthrough project (its `src/main.rs` was rewritten per step; the outputs above are
  verbatim terminal output).
