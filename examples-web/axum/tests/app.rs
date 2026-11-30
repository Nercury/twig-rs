//! The routes, through the whole router (middleware included) with `tower::ServiceExt::oneshot`.

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use http_body_util::BodyExt;
use site::{Config, Site, Templates};
use tower::ServiceExt;

fn app(debug: bool) -> Router {
    let templates = Templates::Directory(Templates::source_directory());
    example_axum::app(Site::new(Config { templates, debug }).expect("the site builds"))
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}

impl Reply {
    fn header(&self, name: header::HeaderName) -> &str {
        self.headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
    }
}

async fn send(app: &Router, request: Request<Body>) -> Reply {
    let response = app.clone().oneshot(request).await.expect("infallible");
    let (parts, body) = response.into_parts();
    let body = body.collect().await.expect("a body").to_bytes();
    Reply {
        status: parts.status,
        headers: parts.headers,
        body: String::from_utf8(body.to_vec()).expect("UTF-8"),
    }
}

fn get(uri: &str) -> Request<Body> {
    Request::get(uri).body(Body::empty()).unwrap()
}

#[tokio::test]
async fn the_home_page_renders_the_layout() {
    let reply = send(&app(true), get("/")).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.header(header::CONTENT_TYPE),
        "text/html; charset=utf-8"
    );
    assert!(
        reply
            .body
            .contains("<title>Twig templates on Rust · Twig on Rust</title>"),
        "{}",
        reply.body
    );
    assert!(
        reply
            .body
            .contains("<a href=\"/\" aria-current=\"page\">Home</a>"),
        "{}",
        reply.body
    );
    assert!(
        reply.body.contains("Rendered by twig-rs. (dev)"),
        "{}",
        reply.body
    );
}

#[tokio::test]
async fn the_locale_follows_accept_language() {
    let request = Request::get("/")
        .header(header::ACCEPT_LANGUAGE, "lt-LT,lt;q=0.9")
        .body(Body::empty())
        .unwrap();
    let reply = send(&app(true), request).await;
    assert!(
        reply.body.contains("<html lang=\"lt\">") && reply.body.contains(">Svečių knyga</a>"),
        "{}",
        reply.body
    );
}

#[tokio::test]
async fn one_handler_serves_html_and_json() {
    let app = app(true);
    let html = send(&app, get("/items?q=tea")).await;
    assert!(
        html.body.contains("<a href=\"/items/1\">Teapot</a>") && !html.body.contains("Lamp"),
        "{}",
        html.body
    );
    assert!(html.body.contains("value=\"tea\""), "{}", html.body);

    let request = Request::get("/items?q=lamp")
        .header(header::ACCEPT, "application/json")
        .body(Body::empty())
        .unwrap();
    let json = send(&app, request).await;
    assert_eq!(json.header(header::CONTENT_TYPE), "application/json");
    assert!(
        json.body.starts_with("[{\"id\":2,\"name\":\"Lamp\""),
        "{}",
        json.body
    );
}

#[tokio::test]
async fn the_fragment_route_renders_one_block() {
    let reply = send(&app(true), get("/items/fragment?q=kettle")).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(
        reply.body.trim_start().starts_with("<div id=\"items\">"),
        "{}",
        reply.body
    );
    assert!(
        reply.body.contains("Kettle") && !reply.body.contains("<nav>"),
        "{}",
        reply.body
    );
}

#[tokio::test]
async fn missing_pages_and_items_get_the_404_template() {
    let app = app(true);
    for uri in ["/no-such-page", "/items/99", "/items/abc"] {
        let reply = send(&app, get(uri)).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{uri}");
        assert!(
            reply.body.contains("<h1>404 Not Found</h1>") && reply.body.contains("<nav>"),
            "{uri}: {}",
            reply.body
        );
    }
    assert_eq!(send(&app, get("/items/2")).await.status, StatusCode::OK);
}

#[tokio::test]
async fn a_template_error_is_the_dev_page_in_debug_and_the_500_template_in_production() {
    let reply = send(&app(true), get("/broken")).await;
    assert_eq!(reply.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(
        reply.body.contains("Twig\\Error\\LoaderError"),
        "{}",
        reply.body
    );
    assert!(
        reply
            .body
            .contains("{{ include(&#039;partials/missing.html.twig&#039;) }}</span>"),
        "{}",
        reply.body
    );

    let reply = send(&app(false), get("/broken")).await;
    assert_eq!(reply.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(
        reply.body.contains("<h1>500 Internal Server Error</h1>"),
        "{}",
        reply.body
    );
    assert!(!reply.body.contains("missing.html.twig"), "{}", reply.body);
}

#[tokio::test]
async fn the_feed_and_the_email_have_their_content_types() {
    let app = app(true);
    let feed = send(&app, get("/feed.xml")).await;
    assert_eq!(
        feed.header(header::CONTENT_TYPE),
        "application/xml; charset=utf-8"
    );
    assert!(
        feed.body
            .starts_with("<?xml version=\"1.0\" encoding=\"utf-8\"?>"),
        "{}",
        feed.body
    );
    let email = send(&app, get("/emails/welcome?name=A%26B")).await;
    assert_eq!(
        email.header(header::CONTENT_TYPE),
        "text/plain; charset=utf-8"
    );
    assert!(email.body.starts_with("Hello A&B,"), "{}", email.body);
}

/// The value of `name="_token"`.
fn csrf_token(html: &str) -> String {
    let start = html
        .find("name=\"_token\" value=\"")
        .expect("a token field")
        + "name=\"_token\" value=\"".len();
    html[start..].split('"').next().unwrap().to_owned()
}

fn post(uri: &str, cookie: &str, body: String) -> Request<Body> {
    Request::post(uri)
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(body))
        .unwrap()
}

#[tokio::test]
async fn the_form_checks_the_csrf_token_and_redirects_with_a_flash() {
    let app = app(true);
    let form = send(&app, get("/guestbook")).await;
    let set_cookie = form.header(header::SET_COOKIE);
    assert!(
        set_cookie.starts_with("sid=") && set_cookie.contains("HttpOnly"),
        "{set_cookie}"
    );
    let cookie = set_cookie.split(';').next().unwrap().to_owned();
    let token = csrf_token(&form.body);

    // a wrong token: the form again, with the error and the values
    let reply = send(
        &app,
        post(
            "/guestbook",
            &cookie,
            "_token=nope&name=Ana&message=Hi".into(),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        reply
            .body
            .contains("The CSRF token is invalid. Please try to resubmit the form."),
        "{}",
        reply.body
    );
    assert!(reply.body.contains("value=\"Ana\""), "{}", reply.body);

    // a blank message
    let reply = send(
        &app,
        post(
            "/guestbook",
            &cookie,
            format!("_token={token}&name=Ana&message=+"),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        reply
            .body
            .contains("<span class=\"error\">This value should not be blank.</span>"),
        "{}",
        reply.body
    );

    // valid: redirect, then the flash once
    let body = format!("_token={token}&name=Ana&message=Hello+%3Cworld%3E%0Abye");
    let reply = send(&app, post("/guestbook", &cookie, body)).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(reply.header(header::LOCATION), "/guestbook");
    assert_eq!(
        reply.header(header::SET_COOKIE),
        "",
        "the session exists already"
    );

    let request = Request::get("/guestbook")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    let page = send(&app, request).await;
    assert!(
        page.body
            .contains("role=\"status\">Thanks for signing, Ana!</p>"),
        "{}",
        page.body
    );
    assert!(
        page.body.contains("<p>Hello &lt;world&gt;<br />\nbye</p>"),
        "{}",
        page.body
    );
    assert!(page.body.contains("Signed in as Ana"), "{}", page.body);
    let request = Request::get("/guestbook")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    assert!(
        !send(&app, request)
            .await
            .body
            .contains("Thanks for signing")
    );

    // the token of another session does not pass
    let other = send(&app, get("/guestbook")).await;
    let other_cookie = other
        .header(header::SET_COOKIE)
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let reply = send(
        &app,
        post(
            "/guestbook",
            &other_cookie,
            format!("_token={token}&name=Eve&message=Hi"),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn the_stylesheet_is_served() {
    let reply = send(&app(true), get("/static/site.css")).await;
    assert_eq!(
        reply.header(header::CONTENT_TYPE),
        "text/css; charset=utf-8"
    );
    assert!(reply.body.contains("nav"));
}
