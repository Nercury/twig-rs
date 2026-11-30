//! The routes, through the whole app (middleware included) with `actix_web::test`.

use actix_web::body::MessageBody;
use actix_web::dev::ServiceResponse;
use actix_web::http::StatusCode;
use actix_web::http::header::{self, HeaderMap, HeaderName};
use actix_web::test::{self, TestRequest};
use site::{Config, Site, Templates};

fn site(debug: bool) -> Site {
    let templates = Templates::Directory(Templates::source_directory());
    Site::new(Config { templates, debug }).expect("the site builds")
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}

impl Reply {
    fn header(&self, name: HeaderName) -> &str {
        self.headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
    }
}

async fn reply(response: ServiceResponse<impl MessageBody>) -> Reply {
    let (status, headers) = (response.status(), response.headers().clone());
    let body = test::read_body(response).await;
    Reply {
        status,
        headers,
        body: String::from_utf8(body.to_vec()).expect("UTF-8"),
    }
}

/// Sends a `TestRequest` to an app made by `test::init_service`; await the `Reply`.
macro_rules! send {
    ($app:expr, $request:expr) => {
        reply(test::call_service($app, $request.to_request()).await)
    };
}

#[actix_web::test]
async fn the_home_page_renders_the_layout() {
    let app = test::init_service(example_actix_web::app(site(true))).await;
    let reply = send!(&app, TestRequest::get().uri("/")).await;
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
}

#[actix_web::test]
async fn the_locale_follows_accept_language() {
    let app = test::init_service(example_actix_web::app(site(true))).await;
    let reply = send!(
        &app,
        TestRequest::get()
            .uri("/")
            .insert_header((header::ACCEPT_LANGUAGE, "lt"))
    )
    .await;
    assert!(
        reply.body.contains("<html lang=\"lt\">") && reply.body.contains(">Svečių knyga</a>"),
        "{}",
        reply.body
    );
}

#[actix_web::test]
async fn one_handler_serves_html_and_json() {
    let app = test::init_service(example_actix_web::app(site(true))).await;
    let html = send!(&app, TestRequest::get().uri("/items?q=tea")).await;
    assert!(
        html.body.contains("<a href=\"/items/1\">Teapot</a>") && !html.body.contains("Lamp"),
        "{}",
        html.body
    );

    let request = TestRequest::get()
        .uri("/items?q=lamp")
        .insert_header((header::ACCEPT, "application/json"));
    let json = send!(&app, request).await;
    assert_eq!(json.header(header::CONTENT_TYPE), "application/json");
    assert!(
        json.body.starts_with("[{\"id\":2,\"name\":\"Lamp\""),
        "{}",
        json.body
    );
}

#[actix_web::test]
async fn the_fragment_route_renders_one_block() {
    let app = test::init_service(example_actix_web::app(site(true))).await;
    let reply = send!(&app, TestRequest::get().uri("/items/fragment?q=kettle")).await;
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

#[actix_web::test]
async fn missing_pages_and_items_get_the_404_template() {
    let app = test::init_service(example_actix_web::app(site(true))).await;
    for uri in ["/no-such-page", "/items/99", "/items/abc"] {
        let reply = send!(&app, TestRequest::get().uri(uri)).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{uri}");
        assert!(
            reply.body.contains("<h1>404 Not Found</h1>") && reply.body.contains("<nav>"),
            "{uri}: {}",
            reply.body
        );
    }
    assert_eq!(
        send!(&app, TestRequest::get().uri("/items/2")).await.status,
        StatusCode::OK
    );
}

#[actix_web::test]
async fn a_template_error_is_the_dev_page_in_debug_and_the_500_template_in_production() {
    let app = test::init_service(example_actix_web::app(site(true))).await;
    let reply = send!(&app, TestRequest::get().uri("/broken")).await;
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

    let app = test::init_service(example_actix_web::app(site(false))).await;
    let reply = send!(&app, TestRequest::get().uri("/broken")).await;
    assert_eq!(reply.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(
        reply.body.contains("<h1>500 Internal Server Error</h1>"),
        "{}",
        reply.body
    );
    assert!(!reply.body.contains("missing.html.twig"), "{}", reply.body);
}

#[actix_web::test]
async fn the_feed_and_the_email_have_their_content_types() {
    let app = test::init_service(example_actix_web::app(site(true))).await;
    let feed = send!(&app, TestRequest::get().uri("/feed.xml")).await;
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
    let email = send!(&app, TestRequest::get().uri("/emails/welcome?name=A%26B")).await;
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

fn post(cookie: &str, body: String) -> TestRequest {
    TestRequest::post()
        .uri("/guestbook")
        .insert_header((header::COOKIE, cookie))
        .insert_header((header::CONTENT_TYPE, "application/x-www-form-urlencoded"))
        .set_payload(body)
}

#[actix_web::test]
async fn the_form_checks_the_csrf_token_and_redirects_with_a_flash() {
    let app = test::init_service(example_actix_web::app(site(true))).await;
    let form = send!(&app, TestRequest::get().uri("/guestbook")).await;
    let set_cookie = form.header(header::SET_COOKIE);
    assert!(
        set_cookie.starts_with("sid=") && set_cookie.contains("HttpOnly"),
        "{set_cookie}"
    );
    let cookie = set_cookie.split(';').next().unwrap().to_owned();
    let token = csrf_token(&form.body);

    let reply = send!(
        &app,
        post(&cookie, "_token=nope&name=Ana&message=Hi".into())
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

    let reply = send!(
        &app,
        post(&cookie, format!("_token={token}&name=Ana&message=+"))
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

    let reply = send!(
        &app,
        post(
            &cookie,
            format!("_token={token}&name=Ana&message=Hello+%3Cworld%3E%0Abye")
        )
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(reply.header(header::LOCATION), "/guestbook");

    let page = send!(
        &app,
        TestRequest::get()
            .uri("/guestbook")
            .insert_header((header::COOKIE, cookie.as_str()))
    )
    .await;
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
    let again = send!(
        &app,
        TestRequest::get()
            .uri("/guestbook")
            .insert_header((header::COOKIE, cookie.as_str()))
    )
    .await;
    assert!(!again.body.contains("Thanks for signing"));
}

#[actix_web::test]
async fn the_stylesheet_is_served() {
    let app = test::init_service(example_actix_web::app(site(true))).await;
    let reply = send!(&app, TestRequest::get().uri("/static/site.css")).await;
    assert_eq!(
        reply.header(header::CONTENT_TYPE),
        "text/css; charset=utf-8"
    );
}
