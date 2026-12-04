//! The framework-free part of the twig-rs web examples, shared by the axum and actix-web apps.
//!
//! - [`Site::new`] builds the [`Environment`]: templates from `examples-web/templates` on disk with `auto_reload` in
//!   debug builds, embedded in the binary in release builds ([`Templates`]); Symfony-style helpers ([`bridge`]).
//! - [`Site::begin`] turns the parts of an HTTP request the site needs ([`RequestInfo`]) into a [`RequestContext`]:
//!   the session, the locale, the matched route. [`Site::render`] passes it to the render as the per-render global
//!   `app`, which templates, macros and the helpers read.
//! - [`Site::render`] and [`Site::render_block`] return a [`Rendered`] page: status, content type (chosen by the
//!   template name, see [`content_type_for`]) and body, which each framework turns into its response type.
//! - [`Site::error_page`] renders the 404 and 500 pages; in debug builds a template error shows a development page
//!   with the source excerpt instead ([`dev_error`]).
//!
//! The session store, the CSRF tokens and the guestbook are in-memory demo code, not something to deploy.

pub mod bridge;
pub mod data;
pub mod dev_error;
pub mod session;

use std::path::PathBuf;
use std::sync::Arc;

use twig::escaper::DefaultStrategy;
use twig::{
    Array, ArrayLoader, Environment, EnvironmentOptions, FilesystemLoader, TemplateWrapper, context,
};

use crate::data::Guestbook;
use crate::session::Sessions;

/// The templates embedded by `build.rs`: `(name, code)` for every file under `examples-web/templates`.
mod embedded {
    include!(concat!(env!("OUT_DIR"), "/templates.rs"));
}

pub use embedded::TEMPLATES as EMBEDDED_TEMPLATES;

/// The stylesheet served at `asset('site.css')`.
pub const STYLESHEET: &str = include_str!("../../static/site.css");

/// Where the templates come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Templates {
    /// Read from a directory by a [`FilesystemLoader`]. With `debug`, `auto_reload` compiles edited templates again
    /// on the next request.
    Directory(PathBuf),
    /// The copies compiled into the binary ([`EMBEDDED_TEMPLATES`]), in an [`ArrayLoader`]: the binary runs
    /// anywhere, and edits need a rebuild.
    Embedded,
}

impl Templates {
    /// `examples-web/templates` of the source tree.
    pub fn source_directory() -> PathBuf {
        PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../templates"))
    }
}

/// How to build the site.
#[derive(Debug, Clone)]
pub struct Config {
    /// The template source.
    pub templates: Templates,
    /// Twig's `debug` (and so `auto_reload`), Symfony's `strict_variables: '%kernel.debug%'`, and the development
    /// error page.
    pub debug: bool,
}

impl Config {
    /// By build: debug builds read the source directory with `debug` on, release builds use the embedded templates
    /// with `debug` off. `SITE_TEMPLATES` (`embedded`, or a directory) and `SITE_DEBUG` (`1`/`0`) override them.
    pub fn from_env() -> Config {
        let templates = match std::env::var("SITE_TEMPLATES") {
            Ok(value) if value == "embedded" => Templates::Embedded,
            Ok(dir) if !dir.is_empty() => Templates::Directory(dir.into()),
            _ if cfg!(debug_assertions) => Templates::Directory(Templates::source_directory()),
            _ => Templates::Embedded,
        };
        let debug = match std::env::var("SITE_DEBUG").as_deref() {
            Ok("1" | "true") => true,
            Ok("0" | "false") => false,
            _ => cfg!(debug_assertions),
        };
        Config { templates, debug }
    }
}

/// The parts of an HTTP request the site uses, borrowed from the framework's request type.
#[derive(Debug, Clone, Copy, Default)]
pub struct RequestInfo<'a> {
    /// `GET`, `POST`, ...
    pub method: &'a str,
    /// The path, without the query string.
    pub path: &'a str,
    /// The query string, without `?`.
    pub query: &'a str,
    /// The `Host` header.
    pub host: Option<&'a str>,
    /// The `Accept-Language` header.
    pub accept_language: Option<&'a str>,
    /// The value of the session cookie ([`session::COOKIE`]).
    pub session_cookie: Option<&'a str>,
}

/// One request, as the site sees it: what [`Site::render`] puts into templates as `app`, and the session.
#[derive(Debug, Clone)]
pub struct RequestContext {
    /// `GET`, `POST`, ...
    pub method: String,
    /// The path, without the query string.
    pub path: String,
    /// The query string, without `?`.
    pub query: String,
    /// `http://` and the `Host` header.
    pub base_url: String,
    /// The locale negotiated from `Accept-Language` (`en` or `lt`).
    pub locale: &'static str,
    /// The name of the route whose pattern matches the path ([`bridge::ROUTES`]).
    pub route: Option<&'static str>,
    session: String,
    cookie: Option<String>,
}

impl RequestContext {
    /// The session id.
    pub fn session(&self) -> &str {
        &self.session
    }

    /// The `Set-Cookie` header value for a session created by this request.
    pub fn set_cookie(&self) -> Option<&str> {
        self.cookie.as_deref()
    }
}

/// A rendered page: what a framework turns into its response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    /// The HTTP status code.
    pub status: u16,
    /// The `Content-Type` header.
    pub content_type: &'static str,
    /// The body.
    pub body: String,
}

impl Rendered {
    /// The same page with another status (a form re-rendered with errors is `422`).
    pub fn with_status(self, status: u16) -> Rendered {
        Rendered { status, ..self }
    }
}

/// The `Content-Type` for a template, from the extension before `.twig` (as Rocket's templates do): `.html.twig` is
/// HTML, `.xml.twig` XML, `.txt.twig` plain text, `.json.twig` JSON. This matches Twig's `autoescape: 'name'`, which
/// escapes `.txt.twig` not at all, `.json.twig` and `.js.twig` for JavaScript and the others for HTML.
pub fn content_type_for(name: &str) -> &'static str {
    let name = name.strip_suffix(".twig").unwrap_or(name);
    match name.rsplit_once('.').map(|(_, extension)| extension) {
        Some("html") => "text/html; charset=utf-8",
        Some("xml") => "application/xml; charset=utf-8",
        Some("txt") => "text/plain; charset=utf-8",
        Some("json") => "application/json",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// The site: the environment and the in-memory state. A cheap handle (an `Arc`), cloned into every handler.
#[derive(Clone)]
pub struct Site {
    inner: Arc<Inner>,
}

struct Inner {
    env: Environment,
    sessions: Arc<Sessions>,
    guestbook: Guestbook,
    debug: bool,
}

impl Site {
    /// Builds the environment for `config` and registers the helpers. Templates compile on first use (in tests,
    /// `every_template_compiles` loads them all).
    ///
    /// # Errors
    ///
    /// When the template directory does not exist.
    pub fn new(config: Config) -> twig::Result<Site> {
        let options = EnvironmentOptions {
            debug: config.debug,
            // Symfony's default: undefined variables and attributes are errors in development only.
            strict_variables: config.debug,
            // escaping by template name: `.txt.twig` is not escaped, `.html.twig` and `.xml.twig` are, for HTML
            autoescape: DefaultStrategy::Strategy("name".to_owned()),
            // `auto_reload` follows `debug`, as in Twig
            ..Default::default()
        };
        let env = match &config.templates {
            Templates::Directory(dir) => {
                Environment::with_options(FilesystemLoader::new([dir.to_string_lossy()])?, options)
            }
            Templates::Embedded => Environment::with_options(
                ArrayLoader::new(EMBEDDED_TEMPLATES.iter().copied()),
                options,
            ),
        };
        env.add_global("site_name", "Twig on Rust")?;
        let sessions = Arc::new(Sessions::new());
        bridge::register(&env, Arc::clone(&sessions))?;
        Ok(Site {
            inner: Arc::new(Inner {
                env,
                sessions,
                guestbook: Guestbook::default(),
                debug: config.debug,
            }),
        })
    }

    /// The environment.
    pub fn environment(&self) -> &Environment {
        &self.inner.env
    }

    /// Whether the site runs with `debug`.
    pub fn debug(&self) -> bool {
        self.inner.debug
    }

    /// The guestbook entries.
    pub fn guestbook(&self) -> &Guestbook {
        &self.inner.guestbook
    }

    /// The request's context: resolves or creates the session, negotiates the locale and matches the route.
    pub fn begin(&self, info: RequestInfo<'_>) -> RequestContext {
        let (session, cookie) = self.inner.sessions.resolve(info.session_cookie);
        RequestContext {
            method: info.method.to_owned(),
            path: info.path.to_owned(),
            query: info.query.to_owned(),
            base_url: format!("http://{}", info.host.unwrap_or("localhost")),
            locale: bridge::negotiate_locale(info.accept_language),
            route: bridge::route_for_path(info.path),
            session,
            cookie,
        }
    }

    /// The per-render globals of a request: `app` ([`bridge::AppVariable`]). Like the environment's globals they
    /// reach every template and macro of the render, and the page's variables win on equal names.
    pub fn globals(&self, request: &RequestContext) -> Array {
        context! { app => bridge::AppVariable::object(&self.inner.sessions, request, self.inner.debug) }
    }

    /// The template `name`, with the request's per-render globals.
    fn load(&self, request: &RequestContext, name: &str) -> twig::Result<TemplateWrapper> {
        Ok(self
            .inner
            .env
            .load(name)?
            .with_globals(self.globals(request)))
    }

    /// Renders a template by name, with status 200 and the content type of its name.
    ///
    /// # Errors
    ///
    /// The template's error (loading, compiling or rendering).
    pub fn render(
        &self,
        request: &RequestContext,
        name: &str,
        page: Array,
    ) -> twig::Result<Rendered> {
        let body = self.load(request, name)?.render(page)?;
        Ok(Rendered {
            status: 200,
            content_type: content_type_for(name),
            body,
        })
    }

    /// Renders one block of a template: the htmx-style fragment of a page that a full render would include.
    ///
    /// # Errors
    ///
    /// The template's error, or Twig's error for a block the template does not have.
    pub fn render_block(
        &self,
        request: &RequestContext,
        name: &str,
        block: &str,
        page: Array,
    ) -> twig::Result<Rendered> {
        let body = self.load(request, name)?.render_block(block, page)?;
        Ok(Rendered {
            status: 200,
            content_type: content_type_for(name),
            body,
        })
    }

    /// An error page for `status`, never failing: with `debug` and an error, the development page with the source
    /// excerpt ([`dev_error::page`]); otherwise `errors/404.html.twig`, `errors/500.html.twig` (any status from 500)
    /// or `errors/error.html.twig`, and plain text if that template fails too. The error is logged to stderr with
    /// its full report (`{:#}`).
    pub fn error_page(
        &self,
        request: &RequestContext,
        status: u16,
        error: Option<&twig::Error>,
    ) -> Rendered {
        if let Some(error) = error {
            eprintln!("{error:#}");
            if self.inner.debug {
                return Rendered {
                    status,
                    content_type: content_type_for(".html"),
                    body: dev_error::page(status, error),
                };
            }
        }
        let name = match status {
            404 => "errors/404.html.twig",
            500.. => "errors/500.html.twig",
            _ => "errors/error.html.twig",
        };
        let page = context! { status_code => status, status_text => status_text(status) };
        match self.render(request, name, page) {
            Ok(rendered) => rendered.with_status(status),
            Err(error) => {
                eprintln!("{error:#}");
                let body = format!("{status} {}\n", status_text(status));
                Rendered {
                    status,
                    content_type: content_type_for(".txt"),
                    body,
                }
            }
        }
    }

    /// Adds a flash message to the request's session, shown by the next page that reads `app.flashes`.
    pub fn add_flash(&self, request: &RequestContext, kind: &str, message: impl Into<String>) {
        self.inner
            .sessions
            .add_flash(&request.session, kind, message.into());
    }

    /// Remembers a user name in the request's session (`app.user`).
    pub fn sign_in(&self, request: &RequestContext, name: &str) {
        self.inner.sessions.set_user(&request.session, name);
    }

    /// A message of the catalogue in the request's locale, with arguments (`%name%` keys), as the `trans` filter
    /// translates it: for flash messages and other text made in Rust.
    pub fn translate(&self, request: &RequestContext, id: &str, arguments: Array) -> String {
        bridge::translate(request.locale, id, &arguments, &mut twig::value::Ignore)
            .unwrap_or_else(|_| id.to_owned())
    }

    /// Whether `token` is the CSRF token `csrf_token(id)` gave this session.
    pub fn is_csrf_token_valid(&self, request: &RequestContext, id: &str, token: &str) -> bool {
        self.inner
            .sessions
            .is_csrf_token_valid(&request.session, id, token)
    }
}

/// The reason phrase of a status code.
pub fn status_text(status: u16) -> &'static str {
    match status {
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        422 => "Unprocessable Content",
        500 => "Internal Server Error",
        _ => "Error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_types_follow_the_extension_before_twig() {
        assert_eq!(
            content_type_for("pages/home.html.twig"),
            "text/html; charset=utf-8"
        );
        assert_eq!(
            content_type_for("feed.xml.twig"),
            "application/xml; charset=utf-8"
        );
        assert_eq!(
            content_type_for("emails/welcome.txt.twig"),
            "text/plain; charset=utf-8"
        );
        assert_eq!(content_type_for("data.json.twig"), "application/json");
        assert_eq!(content_type_for("README"), "application/octet-stream");
    }
}
