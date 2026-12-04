//! Every template compiles, from the directory and embedded, and the pages render with the helpers.

use std::path::Path;

use site::{Config, EMBEDDED_TEMPLATES, RequestInfo, Site, Templates};
use twig::{Array, context};

fn site(templates: Templates, debug: bool) -> Site {
    Site::new(Config { templates, debug }).expect("the site builds")
}

/// The template names under a directory, `/`-separated.
fn names_in(root: &Path, dir: &Path, names: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).expect("readable directory") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            names_in(root, &path, names);
        } else {
            let name = path
                .strip_prefix(root)
                .expect("under root")
                .to_string_lossy()
                .replace('\\', "/");
            names.push(name);
        }
    }
}

#[test]
fn the_embedded_templates_are_the_files_of_the_directory() {
    let root = Templates::source_directory();
    let mut names = Vec::new();
    names_in(&root, &root, &mut names);
    names.sort();
    let embedded: Vec<&str> = EMBEDDED_TEMPLATES.iter().map(|(name, _)| *name).collect();
    assert_eq!(embedded, names);
    for (name, code) in EMBEDDED_TEMPLATES {
        let on_disk = std::fs::read_to_string(root.join(name)).expect("readable template");
        assert_eq!(*code, on_disk, "{name} is embedded as it is on disk");
    }
}

/// A typo in a rarely used template fails here rather than on the first request that needs it.
#[test]
fn every_template_compiles() {
    for (templates, debug) in [
        (Templates::Directory(Templates::source_directory()), true),
        (Templates::Embedded, false),
    ] {
        let site = site(templates, debug);
        for (name, _) in EMBEDDED_TEMPLATES {
            if let Err(error) = site.environment().load(name) {
                panic!("{name} does not compile:\n{error:#}");
            }
        }
    }
}

fn request(site: &Site, path: &str) -> site::RequestContext {
    site.begin(RequestInfo {
        method: "GET",
        path,
        host: Some("example.test"),
        ..Default::default()
    })
}

#[test]
fn pages_render_with_the_helpers_and_the_app_variable() {
    for debug in [true, false] {
        let site = site(Templates::Embedded, debug);
        let req = request(&site, "/items");
        let items = twig::to_value(&site::data::items("")).expect("serializable");
        let page = site
            .render(
                &req,
                "pages/items.html.twig",
                context! { items, query => "" },
            )
            .expect("renders");
        assert_eq!(page.content_type, "text/html; charset=utf-8");
        assert!(
            page.body
                .contains("<a href=\"/items\" aria-current=\"page\">Items</a>"),
            "{}",
            page.body
        );
        assert!(
            page.body.contains("href=\"/static/site.css?v=1\""),
            "{}",
            page.body
        );
        assert!(
            page.body.contains("<a href=\"/items/2\">Lamp</a>"),
            "{}",
            page.body
        );
        // data is escaped
        assert!(
            page.body
                .contains("lights &lt;b&gt;tags&lt;/b&gt; literally"),
            "{}",
            page.body
        );
        assert!(page.body.contains("39,00 €"), "{}", page.body);
    }
}

#[test]
fn the_fragment_is_the_block_alone() {
    let site = site(Templates::Embedded, true);
    let req = request(&site, "/items/fragment");
    let items = twig::to_value(&site::data::items("tea")).expect("serializable");
    let page = site
        .render_block(
            &req,
            "pages/items.html.twig",
            "items",
            context! { items, query => "tea" },
        )
        .unwrap();
    assert!(
        page.body.trim_start().starts_with("<div id=\"items\">"),
        "{}",
        page.body
    );
    assert!(
        page.body.contains("Teapot") && !page.body.contains("Lamp") && !page.body.contains("<nav>")
    );
}

#[test]
fn text_and_xml_templates_get_their_content_type_and_escaping() {
    let site = site(Templates::Embedded, true);
    site.guestbook().add("<Ana>", "Tom & Jerry");
    let req = request(&site, "/emails/welcome");
    let entries = twig::to_value(&site.guestbook().entries()).unwrap();
    let email = site
        .render(
            &req,
            "emails/welcome.txt.twig",
            context! { name => "Ana", entries },
        )
        .unwrap();
    assert_eq!(email.content_type, "text/plain; charset=utf-8");
    assert!(
        email.body.contains("* <Ana>: \"Tom & Jerry\""),
        "{}",
        email.body
    );
    assert!(
        email.body.contains("http://example.test/guestbook"),
        "{}",
        email.body
    );

    let entries = twig::to_value(&site.guestbook().entries()).unwrap();
    let feed = site
        .render(&req, "feed.xml.twig", context! { entries, updated => 0 })
        .unwrap();
    assert_eq!(feed.content_type, "application/xml; charset=utf-8");
    assert!(
        feed.body
            .contains("<content type=\"text\">Tom &amp; Jerry</content>"),
        "{}",
        feed.body
    );
    assert!(
        feed.body
            .contains("<updated>1970-01-01T00:00:00+00:00</updated>"),
        "{}",
        feed.body
    );
}

#[test]
fn flashes_show_once() {
    let site = site(Templates::Embedded, true);
    let req = request(&site, "/");
    site.add_flash(&req, "success", "Saved <it>");
    let first = site
        .render(&req, "pages/home.html.twig", Array::new())
        .unwrap();
    assert!(
        first
            .body
            .contains("<p class=\"flash flash-success\" role=\"status\">Saved &lt;it&gt;</p>"),
        "{}",
        first.body
    );
    let second = site
        .render(&req, "pages/home.html.twig", Array::new())
        .unwrap();
    assert!(!second.body.contains("flash-success"));
}

#[test]
fn error_pages_are_the_templates_in_production_and_the_dev_page_in_debug() {
    let error = |site: &Site, req| {
        site.render(req, "pages/broken.html.twig", Array::new())
            .unwrap_err()
    };

    let production = site(Templates::Embedded, false);
    let req = request(&production, "/broken");
    let page = production.error_page(&req, 500, Some(&error(&production, &req)));
    assert_eq!(page.status, 500);
    assert!(
        page.body.contains("<h1>500 Internal Server Error</h1>") && page.body.contains("<nav>"),
        "{}",
        page.body
    );
    assert!(
        !page.body.contains("missing.html.twig"),
        "production pages do not show the error"
    );

    let development = site(Templates::Embedded, true);
    let req = request(&development, "/broken");
    let page = development.error_page(&req, 500, Some(&error(&development, &req)));
    assert!(
        page.body.contains("<h1>Twig\\Error\\LoaderError</h1>"),
        "{}",
        page.body
    );
    assert!(
        page.body.contains("pages/broken.html.twig line 6"),
        "{}",
        page.body
    );

    let page = development.error_page(&req, 404, None);
    assert_eq!(page.status, 404);
    assert!(
        page.body.contains("<h1>404 Not Found</h1>"),
        "{}",
        page.body
    );
}

#[test]
fn edited_templates_show_on_the_next_render_with_debug() {
    let dir = std::env::temp_dir().join(format!(
        "twig-rs-examples-web-reload-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    for (name, code) in EMBEDDED_TEMPLATES {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, code).unwrap();
    }
    let site = site(Templates::Directory(dir.clone()), true);
    let req = request(&site, "/");
    assert!(
        site.render(&req, "pages/home.html.twig", Array::new())
            .unwrap()
            .body
            .contains("<nav>")
    );
    // the modification time must be after the compilation's second: write a file with a time in the future
    let nav = dir.join("partials/nav.html.twig");
    std::fs::write(&nav, "<nav class=\"edited\"></nav>").unwrap();
    let future = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(&nav)
        .unwrap()
        .set_modified(future)
        .unwrap();
    assert!(
        site.render(&req, "pages/home.html.twig", Array::new())
            .unwrap()
            .body
            .contains("<nav class=\"edited\">")
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Twig runs macros with their arguments and the globals only: the helpers find the request in the per-render global
/// `app` that `Site::render` passes, which macros see.
#[test]
fn helpers_reach_the_request_inside_macros_and_need_a_site_render() {
    let site = site(Templates::Embedded, true);
    let page = || {
        context! {
            form => context! { name => "", message => "" },
            errors => context! { name => "form.required" },
            entries => Vec::<String>::new(),
        }
    };
    let req = request(&site, "/guestbook");
    let body = site
        .render(&req, "pages/guestbook.html.twig", page())
        .unwrap()
        .body;
    let start = body.find("name=\"_token\" value=\"").unwrap() + "name=\"_token\" value=\"".len();
    let token = body[start..].split('"').next().unwrap();
    assert!(site.is_csrf_token_valid(&req, "guestbook", token), "{body}");
    // `trans` inside the `input` macro
    assert!(
        body.contains("<span class=\"error\">This value should not be blank.</span>"),
        "{body}"
    );

    // another request on the same environment: its own session and locale, also inside the macros
    let other = site.begin(RequestInfo {
        method: "GET",
        path: "/guestbook",
        accept_language: Some("lt"),
        ..Default::default()
    });
    let body = site
        .render(&other, "pages/guestbook.html.twig", page())
        .unwrap()
        .body;
    assert!(
        body.contains("<span class=\"error\">Ši reikšmė neturi būti tuščia.</span>"),
        "{body}"
    );
    let start = body.find("name=\"_token\" value=\"").unwrap() + "name=\"_token\" value=\"".len();
    let other_token = body[start..].split('"').next().unwrap();
    assert!(site.is_csrf_token_valid(&other, "guestbook", other_token));
    assert!(!site.is_csrf_token_valid(&other, "guestbook", token));

    let error = site
        .environment()
        .render_string("{{ csrf_token('guestbook') }}", Array::new())
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("csrf_token() needs the request: render with Site::render."),
        "{error}"
    );
}
