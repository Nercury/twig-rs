//! The development loop: error reports with source excerpts (`Error::source_excerpt`, `{:#}`, `{:?}`) and the
//! `auto_reload` option (templates edited on disk are compiled again).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use twig::loader::{ArrayLoader, FilesystemLoader};
use twig::{Array, Environment, EnvironmentOptions, Error, ErrorKind, Source, context};

/// A fresh directory under the system's temporary directory, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "twig-rs-dev-loop-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("temporary directory");
        TempDir(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn write(&self, name: &str, code: &str) {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("template directory");
        }
        // replace the file at once, as editors and deployments do: a render running at the same time sees either
        // the old or the new code, never a file truncated half-way through the write
        let tmp = path.with_extension("tmp-write");
        fs::write(&tmp, code).expect("template written");
        let mut tries = 0;
        while let Err(error) = fs::rename(&tmp, &path) {
            tries += 1;
            assert!(tries < 100, "template replaced: {error}");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn env(&self, options: EnvironmentOptions) -> Environment {
        let loader =
            FilesystemLoader::new([self.0.to_string_lossy().into_owned()]).expect("loader");
        Environment::with_options(loader, options)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// ---- error reports -----------------------------------------------------------------------------------------------

#[test]
fn display_stays_twig_message_and_report_shows_the_source() {
    let env = Environment::new(ArrayLoader::new([(
        "index.html",
        "<ul>\n{% for item in items %}\n  <li>{{ item|upper }</li>\n{% endfor %}\n</ul>\n",
    )]));
    let error = env.render("index.html", Array::new()).unwrap_err();
    assert_eq!(
        error.to_string(),
        "Unexpected \"}\" in \"index.html\" at line 3 column 21."
    );
    let report = "Twig\\Error\\SyntaxError: Unexpected \"}\" in \"index.html\" at line 3 column 21.
 --> index.html:3:21
  |
1 | <ul>
2 | {% for item in items %}
3 >   <li>{{ item|upper }</li>
  |                     ^
4 | {% endfor %}
5 | </ul>";
    assert_eq!(format!("{error:#}"), report);
    assert_eq!(format!("{error:?}"), report);
    let fields = format!("{error:#?}");
    assert!(
        fields.starts_with("Error { kind: Syntax, raw_message: "),
        "{fields}"
    );
}

#[test]
fn excerpt_works_without_debug_for_runtime_errors() {
    let dir = TempDir::new("excerpt");
    dir.write(
        "layout.twig",
        "<main>\n{% block body %}{% endblock %}\n</main>",
    );
    dir.write(
        "page.twig",
        "{% extends 'layout.twig' %}\n{% block body %}\n{{ user.name }}\n{% endblock %}",
    );
    for debug in [false, true] {
        let env = dir.env(EnvironmentOptions {
            debug,
            strict_variables: true,
            ..Default::default()
        });
        let error = env.render("page.twig", Array::new()).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Variable \"user\" does not exist in \"page.twig\" at line 3."
        );
        // Twig's source context has code only with debug
        let code = error.source_context().expect("source").code().to_vec();
        assert_eq!(code.is_empty(), !debug);
        let excerpt = error.source_excerpt(1).expect("excerpt");
        assert_eq!(excerpt.name, "page.twig");
        assert!(excerpt.path.ends_with("page.twig"), "{}", excerpt.path);
        assert_eq!(
            (excerpt.line, excerpt.column, excerpt.first_line),
            (3, None, 2)
        );
        assert_eq!(
            excerpt.lines,
            ["{% block body %}", "{{ user.name }}", "{% endblock %}"]
        );
        let report = format!("{error:#}");
        assert!(
            report.contains("\n2 | {% block body %}\n3 > {{ user.name }}\n4 | {% endblock %}"),
            "{report}"
        );
        assert!(
            report.contains(&format!(" --> {}:3\n", excerpt.path)),
            "{report}"
        );
    }
}

#[test]
fn report_lists_previous_errors_and_handles_missing_parts() {
    let env = Environment::new(ArrayLoader::new([("div", "{{ 1 // 0 }}")]));
    let error = env.render("div", Array::new()).unwrap_err();
    assert_eq!(
        format!("{error:#}"),
        "Twig\\Error\\RuntimeError: An exception has been thrown during the rendering of a template (\"Division by \
         zero\") in \"div\" at line 1.\n --> div:1\n  |\n1 > {{ 1 // 0 }}\ncaused by: DivisionByZeroError: Division by \
         zero"
    );

    // no source, no line: the class and the message only
    let error = Error::runtime("Something failed.");
    assert_eq!(
        format!("{error:?}"),
        "Twig\\Error\\RuntimeError: Something failed."
    );
    assert!(error.source_excerpt(3).is_none());

    // a line past the end of the code: the location without lines
    let error = Error::syntax("Oops.")
        .with_source(Source::new("one line", "short"))
        .with_line(5);
    assert!(error.source_excerpt(1).is_none());
    assert_eq!(
        format!("{error:#}"),
        "Twig\\Error\\SyntaxError: Oops in \"short\" at line 5.\n --> short:5"
    );

    // a previous Twig error shows its class
    let error =
        Error::runtime("Outer.").with_previous(Error::loader("Template \"x\" is not defined."));
    assert_eq!(
        format!("{error:#}"),
        "Twig\\Error\\RuntimeError: Outer.\ncaused by: Twig\\Error\\LoaderError: Template \"x\" is not defined."
    );
}

#[test]
fn excerpt_counts_lines_like_the_lexer_and_cuts_long_lines() {
    let source = Source::new("a\r\nb\rc\n\t{{ x }}\nlast", "eol");
    let error = Error::syntax("Bad.")
        .with_source(source)
        .with_line(4)
        .with_column(Some(5));
    let excerpt = error.source_excerpt(1).expect("excerpt");
    assert_eq!(excerpt.lines, ["c", "\t{{ x }}", "last"]);
    // a tab before the column stays a tab under it
    assert!(error.to_string().ends_with("at line 4 column 5."));
    assert!(
        format!("{excerpt}").contains("\n4 > \t{{ x }}\n  | \t   ^\n"),
        "{excerpt}"
    );

    let long = format!("{}{{{{ oops }}}}{}", "x".repeat(300), "y".repeat(300));
    let error = Error::syntax("Bad.")
        .with_source(Source::new(long.clone(), "long"))
        .with_line(1)
        .with_column(Some(304));
    let report = format!("{error:#}");
    let shown = report
        .lines()
        .find(|line| line.starts_with("1 > "))
        .expect("error line");
    assert!(
        shown.starts_with("1 > ...") && shown.ends_with("..."),
        "{shown}"
    );
    assert_eq!(shown.chars().count(), "1 > ".len() + 3 + 120 + 3);
    let caret = report.lines().last().expect("caret line");
    let caret_at = caret.find('^').expect("caret");
    assert_eq!(&shown[caret_at..caret_at + 4], "oops");
    // the excerpt itself keeps the whole line
    assert_eq!(error.source_excerpt(0).expect("excerpt").lines, [long]);

    // bytes that are not UTF-8
    let error = Error::syntax("Bad.")
        .with_source(Source::new(b"\xff{{ \xe9 }}".to_vec(), "bytes"))
        .with_line(1);
    assert_eq!(
        error.source_excerpt(0).expect("excerpt").lines,
        ["\u{fffd}{{ \u{fffd} }}"]
    );
    assert_eq!(error.kind(), ErrorKind::Syntax);
}

#[test]
fn context_extends_with_request_data() {
    let env = Environment::new(ArrayLoader::new([("p", "{{ a }}{{ b }}{{ c }}")]));
    let mut page = context! { a => 1, b => 2 };
    page.extend([("b", 20), ("c", 30)]);
    assert_eq!(env.render("p", page).unwrap(), "12030");
}

// ---- auto_reload -------------------------------------------------------------------------------------------------

/// The templates of a page using every way a template reaches another one.
fn write_site(dir: &TempDir) {
    dir.write("layout.twig", "[layout {% block body %}{% endblock %}]");
    dir.write("partial.twig", "partial");
    dir.write("blocks.twig", "{% block extra %}trait{% endblock %}");
    dir.write("card.twig", "<card {% block content %}{% endblock %}>");
    dir.write(
        "macros.twig",
        "{% macro hi(name) %}hi {{ name }}{% endmacro %}",
    );
    dir.write(
        "page.twig",
        "{% extends 'layout.twig' %}{% use 'blocks.twig' %}{% import 'macros.twig' as m %}\
         {% block body %}page {% include 'partial.twig' %} {{ block('extra') }} \
         {% embed 'card.twig' %}{% block content %}embedded{% endblock %}{% endembed %} {{ m.hi('you') }}{% endblock %}",
    );
}

const SITE: &str = "[layout page partial trait <card embedded> hi you]";

#[test]
fn auto_reload_compiles_edited_templates_again() {
    let dir = TempDir::new("reload");
    write_site(&dir);
    // auto_reload follows debug, as in Twig
    let env = dir.env(EnvironmentOptions {
        debug: true,
        ..Default::default()
    });
    assert!(env.is_auto_reload());
    assert_eq!(env.render("page.twig", Array::new()).unwrap(), SITE);
    assert_eq!(env.render("page.twig", Array::new()).unwrap(), SITE);

    let edits = [
        (
            "page.twig",
            None,
            "[layout PAGE partial trait <card embedded> hi you]",
        ),
        (
            "layout.twig",
            Some("(LAYOUT {% block body %}{% endblock %})"),
            "(LAYOUT PAGE partial trait <card embedded> hi you)",
        ),
        (
            "partial.twig",
            Some("PARTIAL"),
            "(LAYOUT PAGE PARTIAL trait <card embedded> hi you)",
        ),
        (
            "blocks.twig",
            Some("{% block extra %}TRAIT{% endblock %}"),
            "(LAYOUT PAGE PARTIAL TRAIT <card embedded> hi you)",
        ),
        (
            "card.twig",
            Some("<CARD {% block content %}{% endblock %}>"),
            "(LAYOUT PAGE PARTIAL TRAIT <CARD embedded> hi you)",
        ),
        (
            "macros.twig",
            Some("{% macro hi(name) %}HI {{ name }}{% endmacro %}"),
            "(LAYOUT PAGE PARTIAL TRAIT <CARD embedded> HI you)",
        ),
    ];
    for (name, code, expected) in edits {
        match code {
            Some(code) => dir.write(name, code),
            None => dir.write(
                "page.twig",
                "{% extends 'layout.twig' %}{% use 'blocks.twig' %}{% import 'macros.twig' as m %}\
                 {% block body %}PAGE {% include 'partial.twig' %} {{ block('extra') }} \
                 {% embed 'card.twig' %}{% block content %}embedded{% endblock %}{% endembed %} {{ m.hi('you') }}{% endblock %}",
            ),
        }
        assert_eq!(
            env.render("page.twig", Array::new()).unwrap(),
            expected,
            "after editing {name}"
        );
        assert_eq!(
            env.render("page.twig", Array::new()).unwrap(),
            expected,
            "again after editing {name}"
        );
    }

    // a syntax error is reported until it is fixed; the compiled template stays meanwhile
    dir.write("partial.twig", "{{ oops }");
    let error = env.render("page.twig", Array::new()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Syntax);
    assert_eq!(
        error.to_string(),
        "Unexpected \"}\" in \"partial.twig\" at line 1 column 9."
    );
    assert_eq!(
        env.render("page.twig", Array::new())
            .unwrap_err()
            .to_string(),
        error.to_string()
    );
    dir.write("partial.twig", "fixed");
    assert_eq!(
        env.render("page.twig", Array::new()).unwrap(),
        "(LAYOUT PAGE fixed TRAIT <CARD embedded> HI you)"
    );

    // a deleted template fails (its path stays remembered by the loader, as in Twig)
    fs::remove_file(dir.path().join("partial.twig")).unwrap();
    let error = env.render("page.twig", Array::new()).unwrap_err();
    assert!(error.to_string().contains("partial.twig"), "{error}");
}

#[test]
fn without_auto_reload_compiled_templates_stay() {
    let dir = TempDir::new("no-reload");
    write_site(&dir);
    let env = dir.env(EnvironmentOptions::default());
    assert!(!env.is_auto_reload());
    assert_eq!(env.render("page.twig", Array::new()).unwrap(), SITE);
    for name in [
        "page.twig",
        "layout.twig",
        "partial.twig",
        "blocks.twig",
        "card.twig",
        "macros.twig",
    ] {
        dir.write(name, "changed");
    }
    assert_eq!(env.render("page.twig", Array::new()).unwrap(), SITE);

    // debug without auto_reload, and auto_reload switched on later
    let env = dir.env(EnvironmentOptions {
        debug: true,
        auto_reload: Some(false),
        ..Default::default()
    });
    write_site(&dir);
    assert_eq!(env.render("page.twig", Array::new()).unwrap(), SITE);
    dir.write("partial.twig", "PARTIAL");
    assert_eq!(env.render("page.twig", Array::new()).unwrap(), SITE);
    env.enable_auto_reload();
    assert_eq!(
        env.render("page.twig", Array::new()).unwrap(),
        "[layout page PARTIAL trait <card embedded> hi you]"
    );
    env.disable_auto_reload();
    dir.write("partial.twig", "partial again");
    assert_eq!(
        env.render("page.twig", Array::new()).unwrap(),
        "[layout page PARTIAL trait <card embedded> hi you]"
    );
}

#[test]
fn auto_reload_keeps_held_wrappers_and_unchanged_templates() {
    let dir = TempDir::new("held");
    dir.write("layout.twig", "[{% block body %}{% endblock %}]");
    dir.write(
        "page.twig",
        "{% extends 'layout.twig' %}{% block body %}page{% endblock %}",
    );
    let env = dir.env(EnvironmentOptions {
        auto_reload: Some(true),
        ..Default::default()
    });
    let held = env.load("page.twig").unwrap();
    assert_eq!(held.render(Array::new()).unwrap(), "[page]");
    // a template whose file is written again with the same code is not compiled again: same instance
    dir.write(
        "page.twig",
        "{% extends 'layout.twig' %}{% block body %}page{% endblock %}",
    );
    let again = env.load("page.twig").unwrap();
    assert_eq!(again.render(Array::new()).unwrap(), "[page]");
    dir.write(
        "page.twig",
        "{% extends 'layout.twig' %}{% block body %}new{% endblock %}",
    );
    assert_eq!(env.render("page.twig", Array::new()).unwrap(), "[new]");
    // a wrapper loaded before keeps the template it holds (Twig's objects do too)
    assert_eq!(held.render(Array::new()).unwrap(), "[page]");

    // compile-time deprecations come once per compilation: the same code is not compiled again
    env.set_diagnostics_policy(twig::runtime::DiagnosticsPolicy::Collect);
    let code = "{{ 'a  b'|spaceless }}";
    dir.write("old.twig", code);
    let deprecations = |env: &Environment| env.take_notices().len();
    assert_eq!(env.render("old.twig", Array::new()).unwrap(), "a  b");
    assert_eq!(deprecations(&env), 1);
    dir.write("old.twig", code);
    assert_eq!(env.render("old.twig", Array::new()).unwrap(), "a  b");
    assert_eq!(deprecations(&env), 0);
    dir.write("old.twig", "{{ 'c'|spaceless }}");
    assert_eq!(env.render("old.twig", Array::new()).unwrap(), "c");
    assert_eq!(deprecations(&env), 1);
}

#[test]
fn auto_reload_follows_array_loader_changes_of_held_templates() {
    let loader = std::sync::Arc::new(ArrayLoader::new([
        ("layout", "[{% block body %}{% endblock %}]"),
        (
            "page",
            "{% extends 'layout' %}{% block body %}page{% endblock %}",
        ),
        ("trait", "{% block t %}t1{% endblock %}"),
        ("user", "{% use 'trait' %}{{ block('t') }}"),
    ]));
    for reload in [false, true] {
        let env = Environment::with_shared_loader(
            loader.clone(),
            EnvironmentOptions {
                auto_reload: Some(reload),
                ..Default::default()
            },
        );
        loader.set_template("layout", "[{% block body %}{% endblock %}]");
        loader.set_template("trait", "{% block t %}t1{% endblock %}");
        assert_eq!(env.render("page", Array::new()).unwrap(), "[page]");
        assert_eq!(env.render("user", Array::new()).unwrap(), "t1");
        // the cache key of an ArrayLoader holds the code: a new class; `{% extends %}` loads the parent on every
        // render, while the trait was resolved once by the constructor of the instance
        loader.set_template("layout", "({% block body %}{% endblock %})");
        loader.set_template("trait", "{% block t %}t2{% endblock %}");
        let user = if reload { "t2" } else { "t1" };
        assert_eq!(
            env.render("page", Array::new()).unwrap(),
            "(page)",
            "reload: {reload}"
        );
        assert_eq!(
            env.render("user", Array::new()).unwrap(),
            user,
            "reload: {reload}"
        );
        // string templates extending a reloaded template
        assert_eq!(
            env.render_string(
                "{% extends 'layout' %}{% block body %}s{% endblock %}",
                Array::new()
            )
            .unwrap(),
            "(s)"
        );
    }
}

#[test]
fn auto_reload_works_across_threads() {
    let dir = TempDir::new("threads");
    dir.write("layout.twig", "[{% block body %}{% endblock %}]");
    dir.write(
        "page.twig",
        "{% extends 'layout.twig' %}{% block body %}{{ n }}{% endblock %}",
    );
    let env = dir.env(EnvironmentOptions {
        debug: true,
        ..Default::default()
    });
    std::thread::scope(|scope| {
        for t in 0..4 {
            let env = env.clone();
            scope.spawn(move || {
                for i in 0..200 {
                    let out = env.render("page.twig", context! { n => i }).unwrap();
                    assert!(
                        out == format!("[{i}]") || out == format!("({i})"),
                        "thread {t}: {out}"
                    );
                }
            });
        }
        for _ in 0..20 {
            dir.write("layout.twig", "({% block body %}{% endblock %})");
            dir.write("layout.twig", "[{% block body %}{% endblock %}]");
        }
    });
    dir.write("layout.twig", "({% block body %}{% endblock %})");
    assert_eq!(env.render("page.twig", context! { n => 1 }).unwrap(), "(1)");
}
