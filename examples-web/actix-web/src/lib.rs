//! The example site on actix-web 4: the same routes and templates as the axum app, with actix's ways.
//!
//! - State: the [`Site`] in `web::Data` (actix wraps it in another `Arc`; the `Site` handle itself is one too).
//! - [`site_layer`], a `from_fn` middleware, makes the request's [`RequestContext`] and hands it over as request
//!   data (`web::ReqData`); afterwards it renders the error page of an [`AppError`], which actix keeps in the
//!   response, and sets the session cookie.
//! - Handlers return `Result<Page, AppError>`: [`Page`] is a `Responder`, [`AppError`] a `ResponseError`.

use std::fmt;

use actix_web::body::{BoxBody, MessageBody};
use actix_web::dev::{ServiceFactory, ServiceRequest, ServiceResponse};
use actix_web::http::StatusCode;
use actix_web::http::header::{self, HeaderValue};
use actix_web::middleware::{Next, from_fn};
use actix_web::{App, HttpMessage, HttpRequest, HttpResponse, Responder, ResponseError, web};
use serde::Deserialize;
use site::data::{GUESTBOOK_TOKEN_ID, GuestbookForm};
use site::{Rendered, RequestContext, RequestInfo, Site};
use twig::{Array, context};

/// The app with every route, the default service and the middleware.
pub fn app(
    site: Site,
) -> App<
    impl ServiceFactory<
        ServiceRequest,
        Config = (),
        Response = ServiceResponse<impl MessageBody>,
        Error = actix_web::Error,
        InitError = (),
    >,
> {
    App::new()
        .app_data(web::Data::new(site))
        .wrap(from_fn(site_layer))
        .route("/", web::get().to(home))
        .route("/items", web::get().to(items))
        .route("/items/fragment", web::get().to(items_fragment))
        .route("/items/{id}", web::get().to(item))
        .route("/guestbook", web::get().to(guestbook))
        .route("/guestbook", web::post().to(sign_guestbook))
        .route("/feed.xml", web::get().to(feed))
        .route("/emails/welcome", web::get().to(email_preview))
        .route("/broken", web::get().to(broken))
        .route("/static/site.css", web::get().to(stylesheet))
        .default_service(web::to(not_found))
}

/// A rendered template as a response.
pub struct Page(pub Rendered);

impl Page {
    fn response(self) -> HttpResponse {
        let Rendered {
            status,
            content_type,
            body,
        } = self.0;
        let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        HttpResponse::build(status)
            .content_type(content_type)
            .body(body)
    }
}

impl Responder for Page {
    type Body = BoxBody;

    fn respond_to(self, _: &HttpRequest) -> HttpResponse {
        self.response()
    }
}

/// What a handler can fail with. actix keeps the error in the response it makes, where [`site_layer`] finds it and
/// renders the error page (it has the request context the page needs).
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

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AppError::NotFound => f.write_str("not found"),
            AppError::Template(error) => error.fmt(f),
        }
    }
}

impl ResponseError for AppError {
    fn status_code(&self) -> StatusCode {
        match self {
            AppError::NotFound => StatusCode::NOT_FOUND,
            AppError::Template(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    fn error_response(&self) -> HttpResponse {
        HttpResponse::new(self.status_code())
    }
}

/// The middleware around every route: the request context in, the error page and the session cookie out.
pub async fn site_layer(
    request: ServiceRequest,
    next: Next<impl MessageBody + 'static>,
) -> std::result::Result<ServiceResponse<BoxBody>, actix_web::Error> {
    let site = request
        .app_data::<web::Data<Site>>()
        .expect("the app has a Site")
        .clone();
    let header = |name| {
        request
            .headers()
            .get(name)
            .and_then(|value: &HeaderValue| value.to_str().ok())
    };
    let context = site.begin(RequestInfo {
        method: request.method().as_str(),
        path: request.path(),
        query: request.query_string(),
        host: header(header::HOST),
        accept_language: header(header::ACCEPT_LANGUAGE),
        session_cookie: header(header::COOKIE).and_then(site::session::cookie_value),
    });
    request.extensions_mut().insert(context.clone());

    let mut response = next.call(request).await?.map_into_boxed_body();
    let page = match response
        .response()
        .error()
        .and_then(|error| error.as_error::<AppError>())
    {
        Some(AppError::NotFound) => Some(site.error_page(&context, 404, None)),
        Some(AppError::Template(error)) => Some(site.error_page(&context, 500, Some(error))),
        None => None,
    };
    if let Some(page) = page {
        response = response.into_response(Page(page).response());
    }
    if let Some(cookie) = context
        .set_cookie()
        .and_then(|cookie| HeaderValue::from_str(cookie).ok())
    {
        response.headers_mut().append(header::SET_COOKIE, cookie);
    }
    Ok(response)
}

type Result<T = Page> = std::result::Result<T, AppError>;
type Request = web::ReqData<RequestContext>;

async fn home(site: web::Data<Site>, request: Request) -> Result {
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
    site: web::Data<Site>,
    request: Request,
    search: web::Query<Search>,
    http: HttpRequest,
) -> Result<HttpResponse> {
    let items = site::data::items(&search.q);
    let accept = http
        .headers()
        .get(header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if accept.contains("application/json") {
        return Ok(HttpResponse::Ok().json(items));
    }
    let page = context! { items => twig::to_value(&items)?, query => search.q.as_str() };
    Ok(Page(site.render(&request, "pages/items.html.twig", page)?).response())
}

/// The `items` block of the items page alone: what htmx swaps in while typing.
async fn items_fragment(
    site: web::Data<Site>,
    request: Request,
    search: web::Query<Search>,
) -> Result {
    let page = context! { items => twig::to_value(&site::data::items(&search.q))?, query => search.q.as_str() };
    Ok(Page(site.render_block(
        &request,
        "pages/items.html.twig",
        "items",
        page,
    )?))
}

async fn item(site: web::Data<Site>, request: Request, id: web::Path<String>) -> Result {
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

async fn guestbook(site: web::Data<Site>, request: Request) -> Result {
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
    site: web::Data<Site>,
    request: Request,
    form: web::Form<GuestbookForm>,
) -> Result<HttpResponse> {
    let errors = form.validate(site.is_csrf_token_valid(&request, GUESTBOOK_TOKEN_ID, &form.token));
    if !errors.is_empty() {
        return Ok(
            Page(guestbook_page(&site, &request, &form, errors)?.with_status(422)).response(),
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
    Ok(HttpResponse::SeeOther()
        .insert_header((header::LOCATION, "/guestbook"))
        .finish())
}

async fn feed(site: web::Data<Site>, request: Request) -> Result {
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
    site: web::Data<Site>,
    request: Request,
    query: web::Query<EmailPreview>,
) -> Result {
    let entries = twig::to_value(&site.guestbook().entries())?;
    let page = context! { name => query.name.as_deref().unwrap_or("friend"), entries };
    Ok(Page(site.render(
        &request,
        "emails/welcome.txt.twig",
        page,
    )?))
}

/// A template that fails at runtime: the 500 page.
async fn broken(site: web::Data<Site>, request: Request) -> Result {
    Ok(Page(site.render(
        &request,
        "pages/broken.html.twig",
        Array::new(),
    )?))
}

async fn stylesheet() -> HttpResponse {
    HttpResponse::Ok()
        .content_type("text/css; charset=utf-8")
        .body(site::STYLESHEET)
}

async fn not_found() -> Result<HttpResponse> {
    Err(AppError::NotFound)
}
