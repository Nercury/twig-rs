# twig-rs in web apps

axum and actix-web apps rendering PHP Twig templates with twig-rs. They share the templates (`templates/`) and a
framework-free crate (`site/`); each app holds only its framework code: state, handlers, responses, errors, tests.

This is a Cargo workspace of its own, so the frameworks stay out of twig's dependencies and MSRV. It uses the twig-rs
of this repository by path.

| Crate | Shows |
|---|---|
| [`axum-minimal`](axum-minimal/src/main.rs) | The smallest useful app (~40 lines): an `Environment` as router state, one route, `Html(env.render(...)?)`, a template error as a 500, templates reloaded on edit in debug builds. Start here. |
| [`site`](site/src/lib.rs) | The framework-free part: the environment, templates from disk or embedded, Symfony-style helpers, the request context and `app`, content type by template name, error pages, the demo session/CSRF/flash store. |
| [`axum`](axum/src/lib.rs) | The full site on axum 0.8: `Site` as state, a middleware building the request context and turning errors into error pages, a form with CSRF check and flash redirect, an htmx fragment route, JSON or HTML from one handler. Tests with `tower::ServiceExt::oneshot`. |
| [`actix-web`](actix-web/src/lib.rs) | The same site on actix-web 4: `web::Data<Site>`, a `from_fn` middleware, `Responder` and `ResponseError`, `web::ReqData`. Tests with `actix_web::test`. |

Versions: axum 0.8.9, actix-web 4.20.0, tokio 1.54. Rust 1.89 (actix-web's minimum; twig-rs needs 1.88).

## Running

```bash
cd examples-web
cargo run -p example-axum-minimal     # http://127.0.0.1:3000/?name=you
cargo run -p example-axum             # http://127.0.0.1:3000/
cargo run -p example-actix-web        # http://127.0.0.1:3000/
PORT=8080 cargo run -p example-axum   # another port
cargo test                            # all apps, and every template compiles
```

| Path | Template | Shows |
|---|---|---|
| `/` | `pages/home.html.twig` | `extends`, `block`, `parent()`, `include()`, `path()`, `trans` |
| `/items?q=` | `pages/items.html.twig` | a search; `Accept: application/json` gets JSON from the same handler |
| `/items/fragment?q=` | its `items` block | `TemplateWrapper::render_block`: the part htmx swaps in |
| `/items/{id}` | `pages/item.html.twig` | a path parameter; an unknown id is a 404 |
| `/guestbook` (GET, POST) | `pages/guestbook.html.twig`, `macros/forms.html.twig` | imported macros, `csrf_token()` inside a macro, validation errors (422), flash after a 303 redirect, `nl2br` |
| `/feed.xml` | `feed.xml.twig` | an Atom feed, `application/xml` |
| `/emails/welcome?name=` | `emails/welcome.txt.twig` | a plain-text email, not escaped |
| `/broken` | `pages/broken.html.twig` | a runtime error: the development error page, or `errors/500.html.twig` in production |
| anything else | `errors/404.html.twig` | the 404 page |

The pages are in English and Lithuanian: `curl -H 'Accept-Language: lt' http://127.0.0.1:3000/`.

## Debug and release builds

`site::Config::from_env()` chooses by build:

- **Debug**: templates read from `templates/` by a `FilesystemLoader`, with Twig's `debug`, so `auto_reload` shows
  an edited template on the next request. `strict_variables` follows `debug`, as in Symfony. A template error shows
  a development page with the failing lines (`twig::Error::source_excerpt`) and the full report.
- **Release**: templates embedded in the binary (`site/build.rs` writes `include_str!` entries into `OUT_DIR`; no
  dependency needed), loaded into an `ArrayLoader`. Errors show `errors/500.html.twig`, or plain text if that fails
  too; the report goes to stderr.
- `SITE_TEMPLATES=embedded|<dir>` and `SITE_DEBUG=1|0` override, e.g. `SITE_DEBUG=0 cargo run -p example-axum` for
  the production error pages.

Templates compile on first use, so `site/tests/templates.rs` loads every one, from disk and embedded.

## Symfony-style helpers

`path()`, `url()`, `asset()`, `csrf_token()`, `trans` and `app` come from Symfony, not from Twig core.
`site/src/bridge.rs` implements them with Symfony's names and signatures over small stand-ins (a fixed route table,
an in-memory session store, a two-locale catalogue), enough for these templates. `{% trans %}`, `form_*()`,
`is_granted()`, `dump()` and the Twig Extra filters are not provided.

Request data reaches templates as a per-render global: `Site::render` renders with
`env.load(name)?.with_globals(context! { app => ... })`. Globals reach every template and macro of the render, while a
context variable does not reach a macro (Twig runs a macro with its arguments and the globals only). So `app.user`,
`app.request.query.get('q')`, `app.flashes('success')`, `app.locale`, ... work everywhere, and `url()`,
`csrf_token()` and `trans` (functions with `needs_context`) take the request from `app` in their context, also inside
the form macro. The environment stays shared and unchanged; concurrent requests do not see each other's `app`.

## Demo parts

The session store, the CSRF tokens and the guestbook are in memory, only to give the templates something to show. A
real app uses its framework's session and CSRF crates and a database; how their data reaches templates carries over.

## Not here yet

- **Rocket**: `rocket_dyn_templates` cannot host twig-rs (its `Engine` trait is crate-private); a Rocket app needs
  its own `Responder` for `Rendered` and `Site` as managed state.
- **Streaming**: `Environment::display` writes into any `io::Write` and `{% flush %}` flushes it; a streamed
  response is `spawn_blocking` plus a channel writer, with status and headers sent before rendering starts.
- **Loco, Poem, Salvo**: the axum app transfers directly.
