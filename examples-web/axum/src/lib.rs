//! The example site on axum 0.8: the routes of `site::bridge::ROUTES`, rendered by the shared [`Site`].
//!
//! - State: the [`Site`] (a cheap `Arc` handle holding the twig `Environment`) is the router's state.
//! - [`site_layer`], a middleware, makes the request's [`RequestContext`] (session, locale, route) before the
//!   handler runs and hands it over as a request extension; afterwards it renders the error page of an [`AppError`]
//!   and sets the session cookie.
//! - Handlers return `Result<Page, AppError>`: [`Page`] turns a rendered template into a response, [`AppError`]
//!   (`IntoResponse`) marks the response for the error page, so `?` works on every twig call.

use std::sync::Arc;

use axum::extract::{Form, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Json, Redirect, Response};
use axum::routing::get;
use axum::{Extension, Router};
use serde::Deserialize;
use site::data::{GUESTBOOK_TOKEN_ID, GuestbookForm};
use site::{Rendered, RequestContext, RequestInfo, Site};
use twig::{Array, context};

/// The router with every route, the fallback and the middleware.
pub fn app(site: Site) -> Router {
    Router::new()
        .route("/", get(home))
        .route("/items", get(items))
        .route("/items/fragment", get(items_fragment))
        .route("/items/{id}", get(item))
        .route("/guestbook", get(guestbook).post(sign_guestbook))
        .route("/feed.xml", get(feed))
        .route("/emails/welcome", get(email_preview))
        .route("/broken", get(broken))
        .route("/static/site.css", get(stylesheet))
        .fallback(not_found)
        .layer(middleware::from_fn_with_state(site.clone(), site_layer))
        .with_state(site)
}

/// A rendered template as a response.
pub struct Page(pub Rendered);

impl IntoResponse for Page {
    fn into_response(self) -> Response {
        let Rendered {
            status,
            content_type,
            body,
        } = self.0;
        let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        (status, [(header::CONTENT_TYPE, content_type)], body).into_response()
    }
}

/// What a handler can fail with. The response it makes carries an [`ErrorPage`] marker, which [`site_layer`] replaces
/// with the error page (it has the request context the page needs; `IntoResponse` has no access to it).
#[derive(Debug)]
pub enum AppError {
    /// 404, the `errors/404.html.twig` page.
    NotFound,
    /// A template failed: 500, the development page with `debug`, else `errors/500.html.twig`.
    Template(twig::Error),
}

impl From<twig::Error> for AppError {
    fn from(error: twig::Error) -> Self {
        AppError::Template(error)
    }
}

impl From<twig::value::serde::Error> for AppError {
    fn from(error: twig::value::serde::Error) -> Self {
        AppError::Template(error.into())
    }
}

/// The marker of a response that [`site_layer`] turns into an error page.
#[derive(Clone)]
struct ErrorPage(Option<Arc<twig::Error>>);

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, error) = match self {
            AppError::NotFound => (StatusCode::NOT_FOUND, None),
            AppError::Template(error) => (StatusCode::INTERNAL_SERVER_ERROR, Some(Arc::new(error))),
        };
        let mut response = status.into_response();
        response.extensions_mut().insert(ErrorPage(error));
        response
    }
}

/// The middleware around every route: the request context in, the error page and the session cookie out.
pub async fn site_layer(State(site): State<Site>, mut request: Request, next: Next) -> Response {
    let headers = request.headers();
    let header = |name| {
        headers
            .get(name)
            .and_then(|value: &HeaderValue| value.to_str().ok())
    };
    let context = site.begin(RequestInfo {
        method: request.method().as_str(),
        path: request.uri().path(),
        query: request.uri().query().unwrap_or(""),
        host: header(header::HOST),
        accept_language: header(header::ACCEPT_LANGUAGE),
        session_cookie: header(header::COOKIE).and_then(site::session::cookie_value),
    });
    request.extensions_mut().insert(context.clone());

    let mut response = next.run(request).await;
    if let Some(ErrorPage(error)) = response.extensions_mut().remove::<ErrorPage>() {
        let page = site.error_page(&context, response.status().as_u16(), error.as_deref());
        response = Page(page).into_response();
    }
    if let Some(cookie) = context
        .set_cookie()
        .and_then(|cookie| HeaderValue::from_str(cookie).ok())
    {
        response.headers_mut().append(header::SET_COOKIE, cookie);
    }
    response
}

type Result<T = Page> = std::result::Result<T, AppError>;

async fn home(State(site): State<Site>, Extension(request): Extension<RequestContext>) -> Result {
    Ok(Page(site.render(
        &request,
        "pages/home.html.twig",
        Array::new(),
    )?))
}

#[derive(Deserialize)]
struct Search {
    #[serde(default)]
    q: String,
}

/// One handler, two representations: JSON for `Accept: application/json` (serde, no template), else the page.
async fn items(
    State(site): State<Site>,
    Extension(request): Extension<RequestContext>,
    Query(search): Query<Search>,
    headers: HeaderMap,
) -> Result<Response> {
    let items = site::data::items(&search.q);
    let accept = headers
        .get(header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if accept.contains("application/json") {
        return Ok(Json(items).into_response());
    }
    let page = context! { items => twig::to_value(&items)?, query => search.q };
    Ok(Page(site.render(&request, "pages/items.html.twig", page)?).into_response())
}

/// The `items` block of the items page alone: what htmx swaps in while typing.
async fn items_fragment(
    State(site): State<Site>,
    Extension(request): Extension<RequestContext>,
    Query(search): Query<Search>,
) -> Result {
    let page =
        context! { items => twig::to_value(&site::data::items(&search.q))?, query => search.q };
    Ok(Page(site.render_block(
        &request,
        "pages/items.html.twig",
        "items",
        page,
    )?))
}

async fn item(
    State(site): State<Site>,
    Extension(request): Extension<RequestContext>,
    Path(id): Path<String>,
) -> Result {
    let item = id
        .parse()
        .ok()
        .and_then(site::data::item)
        .ok_or(AppError::NotFound)?;
    Ok(Page(site.render(
        &request,
        "pages/item.html.twig",
        context! { item => twig::to_value(&item)? },
    )?))
}

fn guestbook_page(
    site: &Site,
    request: &RequestContext,
    form: &GuestbookForm,
    errors: Array,
) -> Result<Rendered> {
    let entries = twig::to_value(&site.guestbook().entries())?;
    let page = context! { form => form.values(), errors, entries };
    Ok(site.render(request, "pages/guestbook.html.twig", page)?)
}

async fn guestbook(
    State(site): State<Site>,
    Extension(request): Extension<RequestContext>,
) -> Result {
    Ok(Page(guestbook_page(
        &site,
        &request,
        &GuestbookForm::default(),
        Array::new(),
    )?))
}

/// The form post: the CSRF token and the fields checked; invalid, the form again with the errors (422); valid, a
/// flash message and a redirect (303), so that reloading the next page does not post again.
async fn sign_guestbook(
    State(site): State<Site>,
    Extension(request): Extension<RequestContext>,
    Form(form): Form<GuestbookForm>,
) -> Result<Response> {
    let errors = form.validate(site.is_csrf_token_valid(&request, GUESTBOOK_TOKEN_ID, &form.token));
    if !errors.is_empty() {
        return Ok(
            Page(guestbook_page(&site, &request, &form, errors)?.with_status(422)).into_response(),
        );
    }
    let name = form.name.trim();
    site.guestbook().add(name, form.message.trim());
    site.sign_in(&request, name);
    site.add_flash(
        &request,
        "success",
        site.translate(&request, "guestbook.thanks", context! { "%name%" => name }),
    );
    Ok(Redirect::to("/guestbook").into_response())
}

async fn feed(State(site): State<Site>, Extension(request): Extension<RequestContext>) -> Result {
    let entries = site.guestbook().entries();
    let updated = entries.first().map_or(0, |entry| entry.created);
    let page = context! { entries => twig::to_value(&entries)?, updated };
    Ok(Page(site.render(&request, "feed.xml.twig", page)?))
}

#[derive(Deserialize)]
struct EmailPreview {
    name: Option<String>,
}

/// A text email body, shown as `text/plain` (a mailer would send the same string).
async fn email_preview(
    State(site): State<Site>,
    Extension(request): Extension<RequestContext>,
    Query(query): Query<EmailPreview>,
) -> Result {
    let entries = twig::to_value(&site.guestbook().entries())?;
    let page = context! { name => query.name.unwrap_or_else(|| "friend".into()), entries };
    Ok(Page(site.render(
        &request,
        "emails/welcome.txt.twig",
        page,
    )?))
}

/// A template that fails at runtime: the 500 page.
async fn broken(State(site): State<Site>, Extension(request): Extension<RequestContext>) -> Result {
    Ok(Page(site.render(
        &request,
        "pages/broken.html.twig",
        Array::new(),
    )?))
}

async fn stylesheet() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        site::STYLESHEET,
    )
}

async fn not_found() -> AppError {
    AppError::NotFound
}
