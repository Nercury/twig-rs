# twig-rs in web apps

Example apps that render PHP Twig templates with twig-rs in axum and actix-web. All of them share one set of
templates (`templates/`) and one framework-free crate (`site/`), so the framework code is only what each framework
needs: state, handlers, responses, error mapping and tests.

This directory is a Cargo workspace of its own, outside the main twig-rs workspace: the frameworks stay out of twig's
dependencies and lock file, and their compiler requirement stays out of twig's MSRV. It depends on the twig-rs of this
repository by path.

| Crate | What it shows |
|---|---|
| [`axum-minimal`](axum-minimal/src/main.rs) | The smallest useful app (~40 lines of code): an `Environment` as the router state, one route, `Html(env.render(...)?)`, a template error as a 500 through a newtype implementing `IntoResponse`, templates reloaded when edited in debug builds. Start here. |
| [`site`](site/src/lib.rs) | Everything that does not depend on a framework: building the environment, template source by build (disk or embedded), Symfony-style helpers, the request context and the `app` variable, content type by template name, the 404/500 pages and the development error page, the session/CSRF/flash demo store, and a test that every template compiles. |
| [`axum`](axum/src/lib.rs) | The full site on axum 0.8: `Site` as state, a middleware that builds the request context and turns errors into error pages, handlers returning `Result<Page, AppError>`, a form post with CSRF check and flash redirect, an htmx fragment route, JSON and HTML from one handler. Integration tests with `tower::ServiceExt::oneshot`. |
| [`actix-web`](actix-web/src/lib.rs) | The same site on actix-web 4: `web::Data<Site>`, a `from_fn` middleware, `Responder` and `ResponseError` instead of `IntoResponse`, `web::ReqData` for the request context. Integration tests with `actix_web::test`. |

Versions: axum 0.8.9, actix-web 4.20.0, tokio 1.54. The workspace needs Rust 1.89 (actix-web's minimum); twig-rs
itself needs 1.88.

## Running

```bash
cd examples-web
cargo run -p example-axum-minimal     # http://127.0.0.1:3000/?name=you
cargo run -p example-axum             # http://127.0.0.1:3000/
cargo run -p example-actix-web        # http://127.0.0.1:3000/
PORT=8080 cargo run -p example-axum   # another port
cargo test                            # every app's tests, and every template compiles
```

The pages of the full apps:

| Path | Template | Shows |
|---|---|---|
| `/` | `pages/home.html.twig` | layout inheritance (`extends`, `block`, `parent()`), partials (`include()`), `path()`, `trans` |
| `/items?q=` | `pages/items.html.twig` | a list with a search; `Accept: application/json` gets JSON from the same handler, without a template |
| `/items/fragment?q=` | the `items` block of the same template | `TemplateWrapper::render_block`: the part htmx swaps in while typing |
| `/items/{id}` | `pages/item.html.twig` | a path parameter; an unknown id is the 404 page |
| `/guestbook` (GET, POST) | `pages/guestbook.html.twig`, `macros/forms.html.twig` | macros (`import`), `csrf_token()`, validation errors (422), flash message after a 303 redirect, `nl2br` on escaped input |
| `/feed.xml` | `feed.xml.twig` | an Atom feed: `application/xml`, escaped for HTML (right for XML) |
| `/emails/welcome?name=` | `emails/welcome.txt.twig` | a plain-text email body: `text/plain`, not escaped |
| `/broken` | `pages/broken.html.twig` | a runtime error: the development error page, or `errors/500.html.twig` in production |
| anything else | `errors/404.html.twig` | the 404 page |

`curl -i http://127.0.0.1:3000/items -H 'Accept: application/json'`, `curl http://127.0.0.1:3000/items/fragment?q=tea`
and `curl -H 'Accept-Language: lt' http://127.0.0.1:3000/` (the pages are in English and Lithuanian) show the
variants.

## Development and release builds

`site::Config::from_env()` picks the template source and `debug` by build:

- **Debug builds** (`cargo run`) read `templates/` from disk with a `FilesystemLoader` and set Twig's `debug`, which
  turns on `auto_reload`: an edited page, layout, partial or macro file shows on the next request, without a restart.
  `strict_variables` follows `debug`, as in Symfony, so a typo in a variable name is an error during development. A
  template error shows the development error page: the error class and message, the template lines around the
  failing line (`twig::Error::source_excerpt`) and the full report (`{:#}`).
- **Release builds** (`cargo run --release`) use templates embedded in the binary, which then runs from any
  directory. `site/build.rs` writes a list of `(name, include_str!(path))` entries for every file under `templates/`
  into `OUT_DIR`, and `Site::new` loads it into an `ArrayLoader`; cargo runs the script again when a template
  changes. No dependency is needed for this (`include_dir` or `rust-embed` would do the same with one). Errors show
  `errors/500.html.twig` (extending the layout), or plain text if that template fails too; the report goes to
  stderr.
- `SITE_TEMPLATES=embedded` or `SITE_TEMPLATES=<dir>`, and `SITE_DEBUG=1`/`0`, override the choice (for example the
  production error pages in a debug build: `SITE_DEBUG=0 cargo run -p example-axum`).

Templates compile when first used, so `site/tests/templates.rs` loads every template, from the directory and
embedded, to catch a syntax error in a rarely visited page before a request does.

## The Symfony-style helpers are not Twig core

twig-rs renders Twig's core (its tags, filters, functions, tests and operators) exactly like Twig 3.31.1 on PHP. The
helpers that Symfony apps use in nearly every template come from symfony/twig-bridge and Symfony's components, not
from Twig: `path()`, `url()`, `asset()`, `csrf_token()`, the `trans` filter and the `app` variable. `site/src/bridge.rs`
implements them with the same names and signatures so that templates copied from a Symfony app keep working, on
top of small stand-ins (a fixed route table, a version query string for assets, an in-memory session store, a
two-locale message catalogue). They are an example, with no claim of matching Symfony's behaviour beyond what the
templates here use; `{% trans %}`, `form_*()`, `is_granted()`, `dump()` and the Twig Extra filters are not provided.

How request data reaches templates:

- `app` (`app.user`, `app.request.pathInfo`, `app.request.query.get('q')`, `app.flashes('success')`,
  `app.current_route`, `app.debug`, `app.environment`, `app.locale`) is an object built per request with
  `ObjectBuilder` and merged into the page's context (`Array` implements `Extend`). Reading `app.flashes` removes the
  messages, as in Symfony.
- `url()`, `csrf_token()` and `trans` read the current request from a scope that `Site::render` opens around the
  render on its thread (`bridge::with_request`). They cannot take it from the context: Twig runs a macro with its
  arguments and the globals only, and `csrf_token()` is typically called from a form macro. A render runs on the
  thread that calls it, from start to end, so the scope is exact; a render through `site.environment()` directly has
  no request, and those helpers then fail with a `LogicException`.

## The demo parts

The session store, the CSRF tokens (keyed hashes of the session id with a per-process random key) and the guestbook
are in memory and exist to give the templates something to show. A real app uses its framework's session and CSRF
crates (tower-sessions, actix-session, ...) and a database; only the way their data reaches templates carries over.

## Not here yet

- **Rocket**: `rocket_dyn_templates` cannot host twig-rs (its `Engine` trait is crate-private), so a Rocket app needs
  its own `Responder` for `Rendered` and managed state for `Site`; the `site` crate is ready for it.
- **Streaming**: `Environment::display` writes into any `io::Write`, and `{% flush %}` flushes it; a streamed response
  is `spawn_blocking` plus a channel writer, with the limit that status and headers are sent before rendering starts.
- **Loco, Poem, Salvo**: the axum app transfers to them directly.
