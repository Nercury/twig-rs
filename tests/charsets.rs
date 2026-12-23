//! UTF-8 is the only charset of twig-rs: what the default build refuses, and what it does with UTF-8. The `true-twig`
//! feature has PHP's other charsets, for environments that ask for them.

use twig::loader::ArrayLoader;
use twig::runtime::{Environment, EnvironmentOptions};
use twig::value::Array;
use twig::{ErrorKind, context};

fn environment(template: &str, charset: &str) -> Environment {
    Environment::with_options(
        ArrayLoader::new([("index", template)]),
        EnvironmentOptions {
            charset: charset.to_owned(),
            ..Default::default()
        },
    )
}

#[test]
fn an_environment_with_another_charset_loads_no_template() {
    for charset in ["ISO-8859-1", "windows-1252", "nonsense"] {
        let env = environment("Hello", charset);
        let error = env.load("index").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Runtime);
        assert_eq!(
            error.to_string(),
            format!(
                "The charset \"{}\" of the environment is not supported by twig-rs: templates and data are UTF-8.",
                charset.to_ascii_uppercase()
            )
        );
        // and does once the charset is right
        env.set_charset("utf8");
        assert_eq!(env.render("index", Array::new()).unwrap(), "Hello");
        env.set_charset(charset);
        assert!(env.render("index", Array::new()).is_err());
    }
    for charset in ["UTF-8", "utf-8", "utf8"] {
        let env = environment("{{ _charset }}", charset);
        assert_eq!(env.render("index", Array::new()).unwrap(), "UTF-8");
    }
}

#[test]
fn templates_name_no_other_charset() {
    for (template, charset) in [
        ("{{ s|e('html', 'ISO-8859-1') }}", "ISO-8859-1"),
        ("{{ s|e('js', 'Shift_JIS') }}", "Shift_JIS"),
        ("{{ s|convert_encoding('UTF-16', 'UTF-8') }}", "UTF-16"),
        (
            "{{ s|convert_encoding('UTF-8', 'ISO-8859-1') }}",
            "ISO-8859-1",
        ),
    ] {
        let error = environment(template, "UTF-8")
            .render("index", context! { s => "a" })
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(&format!(
                "iconv(): conversion of charset \"{charset}\" is not supported by twig-rs"
            )),
            "{template}: {error}"
        );
    }
}

/// PHP's results.
#[test]
fn utf8_is_checked_and_cleaned() {
    for (template, expected) in [
        ("{{ s|convert_encoding('UTF-8', 'UTF-8//IGNORE')|raw }}", ""),
        (
            "{{ s|convert_encoding('UTF-8//IGNORE', 'UTF-8')|raw }}",
            "aé",
        ),
        ("{{ 'é'|convert_encoding('UTF-8', 'utf8') }}", "é"),
        ("{{ '<é'|e('html', 'utf-8') }}", "&lt;é"),
        ("{{ 'é'|e('js', 'UTF8') }}", r"\u00E9"),
        // bytes, whatever the charset
        ("{{ 'é'|e('url', 'ISO-8859-1') }}", "%C3%A9"),
    ] {
        assert_eq!(
            environment(template, "UTF-8")
                .render("index", context! { s => &b"a\xff\xc3\xa9"[..] })
                .unwrap(),
            expected,
            "{template}"
        );
    }
}

#[cfg(feature = "true-twig")]
#[test]
fn true_twig_has_the_other_charsets() {
    let env = Environment::with_options(
        ArrayLoader::new([(
            "index",
            "{{ 'é'|convert_encoding('ISO-8859-1', 'UTF-8')|url_encode }}|{{ s|reverse|url_encode }}",
        )]),
        EnvironmentOptions {
            charset: "ISO-8859-1".to_owned(),
            ..EnvironmentOptions::true_twig()
        },
    );
    assert_eq!(
        env.render("index", context! { s => &b"a\xe9"[..] })
            .unwrap(),
        "%E9|%E9a"
    );
}
