# Web framework examples: how other engines integrate, what twig-rs lacks, what to add

Research of 2026-11-30. Goal: decide which web framework examples twig-rs should ship, how they are laid out, and
which small library additions they need, based on how minijinja, Tera, Askama and handlebars-rust are used with axum,
actix-web, Rocket, Loco, Poem and Salvo.

Sources: crates.io API (versions, release dates, downloads on 2026-11-30), GitHub API (stars), and shallow clones of
the repositories at the commits listed below (read only, nothing built or run). A prototype axum app with twig-rs was
built and run locally (section 4). "Unverified" marks claims not checked against code or docs.

| Repository (clone) | Commit, date |
|---|---|
| mitsuhiko/minijinja | 3fca7b7, 2026-11-29 |
| Keats/tera | 4ad3cd3, 2026-11-26 |
| askama-rs/askama, askama-rs/askama_web | 2187259, 2026-11-22; 44e634e, 2026-04-30 |
| sunng87/handlebars-rust | 52b4d5f, 2026-11-25 |
| tokio-rs/axum | 216d1ae, 2026-11-29 |
| actix/examples | aa9f79c, 2026-11-24 |
| rwf2/Rocket | 0ca096f, 2026-11-21 |
| loco-rs/loco | 34fe822, 2026-11-30 |
| poem-web/poem, salvo-rs/salvo | eddf799, 2026-10-28; 45e831e, 2026-11-27 |
| Altair-Bueno/axum-template | f195eda, 2025-07-28 |

rust-embed moved off GitHub (its crates.io repository is `pyrossh.dev/repos/rust-embed`); its README was read from
crates.io.

## 1. Popularity

crates.io downloads of the last 90 days include transitive use (axum is pulled in by tonic and many libraries), so they
overstate direct use; GitHub stars are a second signal.

| Crate | Latest stable (date) | 90-day downloads | MSRV | Stars |
|---|---|---|---|---|
| axum | 0.8.9 (2026-04-14) | 182.3 M | 1.80 | 28.1k |
| actix-web | 4.20.0 (2026-11-17) | 14.1 M | **1.89** | 25.0k |
| rocket | 0.5.4 (2026-11-19); master is 0.6-rc | 2.2 M | 1.89 | 25.8k |
| salvo | 1.2.1 (2026-11-17) | 1.06 M | | 4.5k |
| poem | 3.1.12 (2025-07-28) | 0.92 M | | 4.5k |
| loco-rs | 1.4.0 (2026-11-30) | 0.17 M | 1.94 | 9.7k |
| askama | 0.16.1 (2026-09-04) | 19.3 M | | 1.3k |
| handlebars | 6.4.4 (2026-08-12) | 19.1 M | | 1.5k |
| minijinja | 3.1.0 (2026-11-07) | 17.5 M | | 2.8k |
| tera | 2.4.0 (2026-09-11) | 8.2 M | | 4.4k |
| askama_web | 0.16.0 (2026-04-29) | 0.20 M | | |
| rocket_dyn_templates | 0.3.0 (2026-11-18) | 0.06 M | | |
| axum-template | 3.0.0 (2025-01-02) | 0.10 M | | |
| include_dir / rust-embed | 0.7.4 / 8.14.0 | 23.6 M / 23.3 M | 1.64 / 1.80 | |

twig-rs's MSRV is 1.88: actix-web, Rocket and Loco need newer compilers than twig itself.

## 2. Patterns per engine

### minijinja 3.x

- **Sharing.** `Environment<'static>` in an `Arc<AppState>` (axum `State`) or `web::Data` (actix). Not `Clone`-cheap
  by itself; examples wrap it.
- **Reload.** minijinja 3.0.0 (2026-10-08) discontinued `minijinja-autoreload` (last 2.24.0, 2026-08-12; it used a
  `notify` watcher and rebuilt the environment behind a lock) and built reloading into the engine: a loader returns a
  `TemplateSource` with an up-to-date closure; `path_loader` attaches a check of the file's mtime and size; every
  template lookup (including `extends`, `include`, `import`) runs the check and reloads that template alone.
  `Environment::set_auto_reload` (default on; `UPDATING.md` suggests `cfg!(debug_assertions)`), `clear_templates()`
  for watcher-driven hosts. "Every template lookup now performs a stat call" is accepted as the dev cost.
- **Embedding.** `minijinja-embed`: `embed_templates!("src/templates")` in `build.rs` writes a Rust file of
  `env.add_template(name, source)` calls into `OUT_DIR` (with `cargo:rerun-if-changed`); `load_templates!(&mut env)`
  includes it. The example switches with a `bundled` cargo feature, not with `debug_assertions`. axum's own
  minijinja example uses `include_str!` per template.
- **Async.** Rendering is synchronous in the handler everywhere. Calling async code from a template is done by
  capturing a `tokio::runtime::Handle` in the context and `block_on` inside `spawn_blocking`
  (`examples/function-using-async`).
- **Streaming.** `render_captured_to(ctx, writer)` writes into `io::Write`; one-shot iterators let a loop consume a
  lazy source (`examples/streaming`). No framework streaming example.
- **Errors.** `format!("{:#}", err)` adds debug info (source excerpt, referenced variables) when debug is on;
  `display_debug_info()`, `line()`, `range()`, `template_source()` give the parts.
- **Request helpers.** The actix example binds the `HttpRequest` to a `thread_local!` for the duration of a render so
  that a global `url_for` function can call `req.url_for(...)`. Works only because the render is synchronous on the
  handler's thread.
- **Blocks.** `render_captured` returns state that renders single blocks (htmx fragments).

### Tera 2.x

- Tera 2.0 is a rewrite (macros replaced by components, a global context on the instance, compile-time checks that
  filters/functions exist, so they must be registered before templates load).
- **Sharing.** `web::Data<Tera>`; actix's example builds one `Tera` per worker inside the `HttpServer::new` factory
  (templates parsed once per worker). Poem's example uses a `static LazyLock<Tera>`.
- **Reload.** `Tera::full_reload(&mut self)` re-runs the glob; hosts keep `Arc<Mutex<_>>`/`RwLock` and a `notify`
  watcher (Loco, below). No per-template freshness check.
- **Autoescape** by suffix list (`autoescape_on([".html", ".sql"])`); Tera 2.3 escapes includes by the including
  template.
- `render_block` / `render_to` (writer) exist; `render_str` for one-offs.

### Askama 0.16 (compile-time)

- Templates are Rust structs (`#[derive(Template)]`), compiled into the binary: no loader, no reload (restart with
  `cargo watch`), no embedding question, type-checked context.
- **Responses.** The book (`book/src/frameworks.md`) recommends an app error enum that renders `error.html` (extending
  the layout) with a plain-text fallback if that render fails. `askama_web` (separate crate) derives `IntoResponse` /
  `Responder` / `Reply` for one framework version per feature (`axum-0.8`, `actix-web-4`, `rocket-0.5`, `poem-3`,
  `warp-0.4`, ...); errors become a bare 500 plus a log line (`eprintln`, `log-0.4` or `tracing-0.1` feature).
  `askama_axum` and `rinja` are deprecated in its favour.
- **Examples.** The same small app (layout, language in the URL path, error page) is written once per framework
  (`examples/{axum,actix-web,poem,rocket,warp}-app`). i18n is done in templates with `{% match lang %}`.
- Runtime values: `render_with_values()` passes `Any` values that templates fetch with `askama::get_value`.

### handlebars-rust 6.x

- `set_dev_mode(true)` re-reads and re-parses file-registered templates from disk on **every** render (no mtime
  check); must be set before templates are registered.
- `rust-embed` feature: `register_embed_templates::<Assets>()`. rust-embed itself reads from disk in debug builds and
  embeds in release builds (`debug-embed` forces embedding), so one API covers dev reload and release embedding.
- i18n: actix's `templating/fluent` registers `fluent-templates`' `FluentLoader` as a helper; an extractor reads
  `Accept-Language` and puts `lang` into the context.

## 3. Patterns per framework

### axum 0.8

- Official examples: `examples/templates` (Askama with a local `HtmlTemplate<T>` newtype implementing
  `IntoResponse`; render errors become a 500 with the error text) and `examples/templates-minijinja`
  (`Arc<AppState { env }>` as `State`, `include_str!` templates, `unwrap()` on errors).
- Tests: `app().oneshot(Request::get(...))` with `tower::ServiceExt` and `http-body-util`.
- `axum-template` (third party): an engine-agnostic `TemplateEngine` trait (`render<S: Serialize>(key, data)`),
  `RenderHtml(key, engine, data)` responder, and a `Key` extractor that uses the matched route as template name.
- Orphan rule: a user crate cannot implement `IntoResponse` for `twig::Error`; every engine's users write a newtype.

### actix-web 4

- `actix/examples/templating`: askama, fluent (+handlebars), handlebars, minijinja (still on minijinja 2 with
  `minijinja-autoreload`, enabled by `TEMPLATE_AUTORELOAD=true`), sailfish, tera, tinytemplate, yarte.
- State: `web::Data<T>`; a custom `FromRequest` extractor (`MiniJinjaRenderer`) hides the state lookup.
- Error pages: `ErrorHandlers` middleware renders `error.html` for 404 (and other statuses) with a plain-text fallback.
- Workers are single-threaded runtimes; a synchronous render blocks only its worker.

### Rocket 0.5 / 0.6-rc

- `rocket_dyn_templates` (in the Rocket repo, `contrib/dyn_templates`): features `tera`, `handlebars`, `minijinja`;
  a `Templating` fairing discovers files under `template_dir` by engine extension (`.tera`, `.hbs`, `.j2`); the
  second-to-last extension sets the Content-Type (`index.html.tera` → HTML, `data.json.tera` → JSON, none →
  `text/plain`). In debug builds a `notify` watcher marks changes and every request reloads all engines if needed;
  release builds cannot reload. `Template::render(name, context!)` is the responder; `Metadata` guard renders to
  `String`.
- The `Engine` trait is `pub(crate)`: a third-party engine such as twig-rs cannot plug into `rocket_dyn_templates`
  and needs its own `Responder` and managed state.

### Loco 1.4 (Rails-like, on axum, uses Tera 2)

- `ViewEngine<E>` is an axum `Extension` installed by an initializer; `format::view(&v, "home/hello.html", data)`.
  The `ViewRenderer` trait (`render<S: Serialize>(&self, key, data) -> Result<String>`) is public, so another engine
  can be plugged in (unverified in practice).
- Debug builds: `Arc<Mutex<HotReloadingTeraEngine>>` + `notify` watcher setting a dirty flag; the next render
  rebuilds Tera (the mutex is held during the render, so dev renders are serialized). Release: `embedded_assets`
  feature, templates generated by a build script.
- Request-scoped helpers: the CSRF token reaches the `csrf_token()`, `csrf_field()`, `csrf_meta_tags()` Tera
  functions through a `tokio::task_local!` set by the forgery-protection middleware. i18n: `fluent-templates`'
  `FluentLoader` registered as a `t()` function.

### Poem 3, Salvo 1.x

- Poem: `examples/poem/tera-templating` with a `static LazyLock<Tera>` and `InternalServerError` mapping; Poem has
  built-in `csrf` (`CsrfToken` extractor) and `i18n` (fluent, `Locale` extractor) features and `embed` (rust-embed)
  static files. No template integration in the crate itself (an old `template` feature appears in its changelog only).
- Salvo: `examples/template-askama` only (`res.render(Text::Html(tmpl.render().unwrap()))`); built-in csrf, flash,
  session, static-embed crates.

### Server-rendered apps without Leptos/Dioxus

The htmx-style pattern (full page on first load, one block on later requests) is served by block rendering: Tera's
`render_block`, minijinja's captured state, Askama's `#[template(block = "...")]` (unverified for 0.16). twig-rs has
`TemplateWrapper::render_block` already.

### Cross-cutting summary

| Concern | What the ecosystem does |
|---|---|
| Sharing | `Arc` in axum `State`, actix `web::Data`, Rocket managed state, `static LazyLock`, axum `Extension` (Loco) |
| Dev reload | per-lookup freshness check (minijinja 3, the newest design), re-read on every render (handlebars dev mode), watcher + rebuild (Rocket, Loco, old minijinja-autoreload) |
| Release embedding | build script into `OUT_DIR` (minijinja-embed, Loco), `include_str!` lists, rust-embed (disk in debug, embedded in release), compile time (Askama) |
| Async | render synchronously inside the async handler; no example uses `spawn_blocking` for rendering |
| Streaming | engines can write into `io::Write`; no framework example streams HTML |
| Errors | newtype implementing the framework's response trait; error template extending the layout with a plain-text fallback; bare 500 + log (askama_web); debug excerpt in development (minijinja `{:#}`) |
| Content type / escaping | by the second-to-last extension (Rocket); escaping by suffix (Tera) or by Askama's extension config |
| Request helpers | `thread_local!` (minijinja actix), `tokio::task_local!` (Loco CSRF), values in the context (most), framework extractors (Poem `CsrfToken`, `Locale`) |
| i18n | fluent-templates as a function/helper reading the language from the context; per-language match in Askama |
| Testing | `tower::ServiceExt::oneshot` (axum), render-and-assert unit tests (Poem), compile-time checks (Askama), eager parsing at load (Tera, minijinja-embed panics on bad templates) |

## 4. twig-rs today, checked in code and in a prototype

### What exists (verified in `src/`)

- `Environment` is `Clone + Send + Sync`; a clone is an `Arc` increment (`struct Environment { inner: Arc<Inner> }`).
  It can be the axum `State` itself, no `Arc<AppState>` needed.
- Loaders: `ArrayLoader` (in-memory, `set_template` after creation), `FilesystemLoader` (namespaces, Twig's checks),
  `ChainLoader`, and the `Loader` trait for others. No loader for embedded directories, but `ArrayLoader::new` takes
  any iterator of `(name, code)`.
- Compiled templates live in memory per environment, keyed by a class key built from `Loader::get_cache_key` and the
  options (Twig's `cache` option has no equivalent). The cache key of `FilesystemLoader` is the path; that of
  `ArrayLoader` is `name:code`.
- `EnvironmentOptions::auto_reload` (default follows `debug`) is **stored but never read**: `is_auto_reload()`
  returns it and `is_template_fresh(name, time)` implements Twig's check, but `load_template_index` never calls it.
  The docs say so ("The environment keeps its compiled templates in memory and does not ask this itself").
- `FilesystemLoader` remembers found paths and failed lookups until a path is added (as Twig does per PHP process):
  in a long-running server a template created after a failed lookup stays "not defined".
- Rendering: `render` (String), `render_bytes`, `display(name, ctx, &mut dyn Sink)` where every `io::Write` is a
  `Sink` and `{% flush %}` calls `flush()`. `TemplateWrapper::render_block`, `display_block`, `stream_block`.
- Context: anything `Into<Array>` (`context!`, maps, pair arrays), serde with `to_context` / `to_value`.
- Globals: `add_global` before the first load; afterwards only existing globals change, environment-wide (so not
  usable for per-request data on a shared environment). `reset_globals` re-asks extensions.
- Functions with `needs_context()` read the render's context (`call.context()`), which gives request-scoped helpers
  without thread- or task-locals.
- Errors: `twig::Error` (`Send + Sync`) with `kind`, `class_name`, `raw_message`, `template_line`, `source_context`
  (a `Source` with name, path and code), `previous`. Without `debug` the compiled source keeps no code
  (`compile_loaded` → `without_code`), so an error excerpt needs `debug: true` or a second loader call.
- Template blocks, macros, `BlockChain`, sandbox, extensions: complete.

### The prototype

A scratch crate (axum 0.8.9, tokio, tokio-stream, path dependency on twig with `serde`) rendered a layout, a page
with an included partial, an htmx-style block, a JSON route, two error pages and a streamed page, with
`path()`/`csrf_token()` functions and an `app` variable (user, flashes). It ran in three modes: filesystem without
reload, filesystem with a hand-written reloader, embedded templates. What it showed:

- **Works as is:** `Environment` as cheap shared state; synchronous `render` inside async handlers; `render_block`
  for fragments; `display` into a channel writer on `spawn_blocking` streams chunk by chunk at each `{% flush %}`
  (measured: five chunks 200 ms apart); `needs_context` functions read a per-request `_csrf` key; embedded templates
  through `include_str!` into an `ArrayLoader`; the error page shows class, message, name, path, line and a source
  excerpt (with `debug: true`); autoescaping of context data and flashes.
- **Confirmed gap:** with `debug: true` (so `auto_reload` true) an edited partial was **not** picked up.
- **Workaround 1 (used in the prototype):** rebuild the whole environment when the newest mtime under the template
  directory changes (directory walk at most every 200 ms; environment behind `RwLock`). Correct, about 80 lines per
  app, and needs the environment construction in a closure.
- **Workaround 2 (tested separately):** a wrapper loader that appends the file's mtime to `get_cache_key`. Edits of
  pages, parents and includes were picked up (parents and includes are loaded on each render). Limits: old programs
  are never freed, a `{% use %}` trait stays stale (traits are resolved when a template instance is constructed),
  and `FilesystemLoader` has no public way to get a path without reading the file.
- **Friction:** merging request data into a page context needs a loop (`Array` has `FromIterator` but no `Extend`);
  `PhpString::to_string_lossy()` returns a `Cow` that borrows a temporary, so `.into_owned()` is needed in most
  function bodies; the `IntoResponse` newtype and the dev error page are ~70 lines every app would copy; nothing
  compiles all templates up front, so a typo in a rarely used template surfaces on first request.

## 5. Gaps, ranked

1. **No dev reload.** `auto_reload` is a no-op and the filesystem loader's caches never expire. Every other dynamic
   engine has a story; minijinja 3 just moved to exactly Twig's model (per-template freshness check on lookup).
2. **No error report helper.** A dev error page with the source excerpt is possible but hand-written; minijinja
   offers it through `{:#}`.
3. **No framework glue** (`IntoResponse`/`Responder`, content type by extension). Every engine except Askama leaves
   this to apps or a separate crate; acceptable for now.
4. **Context merging** is clumsy (no `Extend for Array`).
5. **No eager compile check** of a template directory (Tera and minijinja-embed fail at load; Askama at build).
6. **Embedding** needs no new type (`ArrayLoader` + `include_str!`/`include_dir`/rust-embed), only an example.
7. **Streaming and async** need no library change: synchronous rendering matches the ecosystem; streaming is glue
   (`spawn_blocking` + `display` + channel). Request-scoped data through the context avoids the
   `thread_local!`/`task_local!` traps (a `task_local!` is lost on `spawn_blocking`).
8. Symfony-side helpers (`path`, `url`, `asset`, `csrf_token`, `|trans`, `app`) are not Twig core (they come from
   symfony/twig-bridge), so they belong in examples, not in the crate.

## 6. Proposal

### 6.1 Library additions (core, no new dependencies)

**A. Make `auto_reload` work (highest value).** Twig's semantics: when the option is on, `loadTemplate()` recompiles
a template whose loader says it is no longer fresh relative to the time it was compiled.

```rust
// No new public API: EnvironmentOptions { auto_reload: Some(true), .. } or debug: true.
let env = Environment::with_options(FilesystemLoader::new(["templates"])?, EnvironmentOptions {
    debug: cfg!(debug_assertions),          // auto_reload follows debug, as in Twig
    ..Default::default()
});
```

Implementation sketch: store the compile time (Unix seconds, as Twig's cache timestamp) with each program; in
`load_template_index`, when `auto_reload` is on and the class is cached, call `is_template_fresh(name, compiled_at)`;
if stale, compile again, replace the program, and drop **all** cached template instances (instances hold resolved
traits and parents; reconstructing an instance is cheap, the programs of fresh templates are kept). Check on every
load like minijinja 3 (in the prototype's debug build, 1,000 renders of a three-template page with a stat and a read per load took
0.16 s in all, render included), or once
per template per top-level render if profiling says so. `FilesystemLoader::is_fresh` already ports
`filemtime($path) < $time` (seconds; the strict `<` makes a same-second edit count as stale). Production is
unaffected (off unless `debug` or set). Open points: whether to add a twig-rs `Environment::clear_template_cache()`
for watcher-driven hosts (Twig has no in-memory equivalent, so it would be a host API listed as such), and a way to
forget `FilesystemLoader`'s failed lookups (a template created after a "not defined" error); both can wait for a
user.

**B. Error excerpt.** A small, framework-free helper for dev pages and logs:

```rust
impl Error {
    /// Lines `line - radius ..= line + radius` of the source the error points at, when the source has code
    /// (always with `debug`; without it the loader is asked again by name).
    pub fn source_excerpt(&self, radius: usize) -> Option<SourceExcerpt>;
}
pub struct SourceExcerpt { pub name: String, pub path: String, pub line: i64, pub first_line: i64, pub lines: Vec<String> }
```

HTML rendering of the page stays in the examples (escaping and styling are app concerns).

**C. `impl<K: Into<ArrayKey>, V: Into<Value>> Extend<(K, V)> for Array`** in twig-value: `ctx.extend(page)` merges
request data and page data with PHP's key rules, last write wins (the order Twig uses for globals and context).

**D. Optional, later:** a documented helper or example function that walks a directory and `load`s every
`*.twig` name, for a "all templates compile" test and for warming the cache at startup. It can live in the examples
first.

Not proposed: an async render API (no engine has one for HTML; renders are CPU-bound), a streaming adapter in core,
an embedded-directory loader type, a framework crate (see 6.4).

### 6.2 Which frameworks

1. **axum** (first): most used, the official examples set the expected shape, MSRV below twig's.
2. **actix-web**: second by stars and direct use; different state and error model (`web::Data`, `ResponseError`,
   `ErrorHandlers`), so it shows the core is framework-neutral. MSRV 1.89 > 1.88 (see layout).
3. **Rocket** (optional, after 1 and 2): popular by stars but small by downloads; `rocket_dyn_templates` cannot host
   twig (`Engine` is `pub(crate)`), so the example would show a custom `Responder` that picks the Content-Type from the
   second-to-last extension, which is also what users would ask for.
4. **Loco** (defer): small user base, MSRV 1.94, and an integration means implementing its `ViewRenderer` against a
   moving 1.x API; worth a note in the README once A exists, an example only on demand.
5. Poem, Salvo, warp: skip; the axum example transfers directly.

### 6.3 Layout

A separate Cargo workspace at the repository root, `examples-web/`, not a member of the main workspace:

```
examples-web/
  Cargo.toml            # [workspace] members = ["site", "axum-minimal", "axum", "actix-web"(, "rocket")]
  Cargo.lock            # committed
  README.md             # how to run each, dev vs release behaviour
  templates/            # one set of Twig templates for all frameworks
    base.html.twig  partials/  pages/  errors/{404,500}.html.twig  emails/welcome.txt.twig  feed.xml.twig
  site/                 # framework-free library crate shared by the apps
  axum-minimal/         # one file: shared Environment, one route, error -> 500
  axum/  actix-web/  rocket/
```

Why separate: axum/actix/tokio stay out of twig's dev-dependencies and `Cargo.lock`; the main check list
(`clippy --workspace`, `test --workspace`, `cargo +1.88 check --workspace`, `cargo deny check`) keeps its speed and
its MSRV (actix-web and Rocket need 1.89); the published `twig` package's `include` list does not cover
`examples-web/`. The cost is bit rot: add `cargo +stable test --manifest-path examples-web/Cargo.toml --workspace`
and the matching clippy line to `reference/conventions.md`. Putting the apps under `examples/` instead would mix them
into the package's `/examples/**` include (cargo skips nested packages when packaging, unverified for this exact
layout) and confuse example auto-discovery.

### 6.4 What the examples demonstrate

`site` (framework-free, used by every app):

- `build_environment(mode)`: options, `add_global("site_name", ...)`, functions, extension; one function so that the
  environment can be rebuilt.
- Template source by build: debug builds use `FilesystemLoader` on `templates/` with `debug: true` (reload through A;
  until A lands, the rebuild-on-mtime reloader from the prototype); release builds embed the directory
  (`include_dir!` into an `ArrayLoader`, no build script), overridable with an environment variable for testing.
- Symfony-compatible helpers so that templates copied from a Symfony app work: `path(name, params)`, `url(...)`,
  `asset(path)`, `csrf_token(id)` (reads a per-request value through `needs_context`), a `trans` filter (reads the
  locale from the context; a small in-memory catalogue, pluggable for fluent), and an `app` object built with
  `ObjectBuilder` per request: `app.user`, `app.request` (path, method, locale), `app.flashes(type)`, `app.debug`.
  These are symfony/twig-bridge names, not Twig core; the example says so.
- `RequestContext::merge(page)`: request data plus page data in one context (uses C).
- Dev error page: exception class, message, `source_excerpt` (B) with the failing line marked, the `previous` chain;
  production renders `errors/500.html.twig` (extending the layout) and falls back to plain text if that fails.
- `content_type_for(name)`: from the second-to-last extension (`.html.twig` → `text/html; charset=utf-8`,
  `.xml.twig`, `.txt.twig`, `.json.twig`), consistent with `autoescape: 'name'`.
- A test that every template compiles (D) and render tests with `ChainLoader` putting test overrides first.

Each framework app (same routes, so the README can compare them):

- shared `Environment` in the framework's state (`State<AppState>` / `web::Data` / managed state);
- layout inheritance, partials via `include`, a macro library via `import`;
- a list page with an htmx fragment route (`render_block("items", ...)`);
- a form with CSRF token and flash messages (in-memory session store; POST validates the token, redirects with a
  flash);
- JSON and HTML from the same handler (content negotiation on `Accept`) to show where templates stop;
- 404 and 500 pages through templates; the dev error page in debug builds;
- a plain-text email body and an XML feed rendered from templates (content type and escaping by name);
- an optional streamed route (`spawn_blocking` + `display` + channel writer, `{% flush %}`), documented with its
  limits: status and headers are sent before rendering, so a mid-stream error can only cut the body;
- integration tests (`tower::ServiceExt::oneshot` for axum, `actix_web::test` for actix).

`axum-minimal` is the 40-line answer to "how do I use twig with axum": `Environment` as state, `Html(env.render(...)?)`
through a newtype error, nothing else.

### 6.5 A framework crate?

Not now. askama_web shows demand for derive-free glue, but its maintenance is one feature per framework version
(`axum-0.7`, `axum-0.8`, `cot-0.3` ... `cot-0.6`). The glue twig users need is about 100 lines (response newtype,
content type, error page), which the examples carry. Revisit after the release if the same code is copied into issues
or apps; if so, one crate `twig-web` with versioned features (`axum-0.8`, `actix-web-4`) offering a `Template { name,
context }` response, the dev error page and `content_type_for`, keeping `twig` itself free of framework
dependencies.

### 6.6 Order of work

1. C (`Extend for Array`) and B (`source_excerpt`): small, unblock clean examples.
2. `examples-web/` with `site`, `axum-minimal` and `axum`, using the prototype's reloader as a stopgap.
3. A (`auto_reload`), then drop the stopgap reloader from the examples; README section "Using twig-rs in a web app".
4. `actix-web`, then optionally `rocket`.

Risks: A changes behaviour of environments that set `debug: true` in production (they start stat'ing files, as Twig
does); the examples' Symfony helpers may suggest more Symfony compatibility than twig-rs offers (the README must
state that only Twig core is exact); a separate workspace can rot unless it is in the check list.

## 7. Unverified

- That Loco's `ViewRenderer` can host twig-rs without other Tera assumptions.
- Askama 0.16's block rendering attribute name.
- That `cargo package` would skip `examples/<app>/Cargo.toml` packages if they were placed under `examples/`.
- Poem's past `template` feature (only a changelog line was found).
- Exact signatures of Symfony's `app.flashes()` / `app.locale` in the Symfony version users copy templates from.
