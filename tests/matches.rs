//! The `matches` operator on the default regex engine (`RustRegex`): the tables of the guide's page on porting
//! templates (`src/guide/porting_templates.md`), PHP's modifiers and errors, and the engine's bounds. With the
//! `true-twig` feature the PHP side of the tables is checked against PCRE2.

use std::sync::Arc;

use twig::loader::ArrayLoader;
use twig::runtime::{Environment, EnvironmentOptions, RegexEngine, RegexError, RustRegex};
use twig::value::Array;
use twig::value::stack::GROWS;
use twig::{ErrorKind, context};

fn run(engine: &dyn RegexEngine, pattern: &str, subject: &str) -> Result<bool, RegexError> {
    engine.is_match(pattern.as_bytes(), subject.as_bytes())
}

/// PHP's answer, where PCRE2 is compiled in.
#[track_caller]
fn assert_php(pattern: &str, subject: &str, expected: bool) {
    #[cfg(feature = "true-twig")]
    assert_eq!(
        run(&twig::runtime::PcreRegex, pattern, subject),
        Ok(expected),
        "PCRE2: {pattern} on {subject:?}"
    );
    #[cfg(not(feature = "true-twig"))]
    let _ = (pattern, subject, expected);
}

/// Patterns that mean the same in both engines.
#[test]
fn common_patterns_are_unchanged() {
    let engine = RustRegex::new();
    for (pattern, subject, expected) in [
        ("/o/", "foo", true),
        (r"/a\/b/", "a/b", true),
        (r"{^\d{2,3}$}", "123", true),
        ("(B)i", "abc", true),
        ("  /b/ \n", "abc", true),
        (r"/^\d+$/D", "123\n", false),
        (r"/^[\w.+-]+@[\w-]+\.[\w.-]+$/", "a.b@c.de", true),
        (r"/^[\w\-\.]+$/", "a-b.c", true),
        (
            r"~^(https?|ftp)://[^\s/$.?#].[^\s]*$~i",
            "HTTP://a.b/c",
            true,
        ),
        (r"/^\+?[0-9\s\-\(\)]{7,}$/", "+1 (23) 456-789", true),
        (r"/a\-b\'\#\%\@\,\:\;\=\!\~\&\`/", "a-b'#%@,:;=!~&`", true),
        (r"/^[]a]+$/", "]a", true),
        (r"/^[^]a]+$/", "]", false),
        (r"/(?<n>a)(?i)B/", "ab", true),
        ("/a.b/", "a\nb", false),
        ("/a.b/s", "a\nb", true),
        ("/^b$/m", "a\nb\nc", true),
        ("/a b # comment/x", "ab", true),
        ("/^a.+?b$/U", "axb", true),
        ("/(a)|b/A", "b", true),
        ("/(a)|b/A", "cb", false),
        ("/a/SXn", "a", true),
        // bytes without `u`, characters with it
        ("/^.$/", "é", false),
        ("/^.$/u", "é", true),
        (r"/^\w+$/", "é", false),
        (r"/^\w+$/u", "é", true),
        (r"/^\d$/", "٣", false),
        (r"/^\d$/u", "٣", true),
        ("/É/i", "é", false),
        ("/É/iu", "é", true),
        (r"/^\p{Latin}+$/u", "né", true),
        ("/^[^a]$/", "é", false),
        ("/^[^a]$/u", "é", true),
        ("//", "", true),
        ("/^é?$/u", "", true),
    ] {
        assert_eq!(
            run(&engine, pattern, subject),
            Ok(expected),
            "{pattern} on {subject:?}"
        );
        assert_php(pattern, subject, expected);
    }
}

/// The first table of the porting page: what is refused, and that the rewriting does what PHP does.
#[test]
fn refused_patterns_and_what_to_write_instead() {
    let engine = RustRegex::new();
    for (php, rewritten, subject, expected) in [
        ("/(?>a+)b/", "/(?:a+)b/", "aab", true),
        ("/{{ x }}/", r"/\{\{ x }}/", "{{ x }}", true),
        ("/^a{,3}$/", "/^a{0,3}$/", "aa", true),
        ("/^[[a]$/", r"/^[\[a]$/", "[", true),
        (r"/^\d\Z/", r"/^\d\n?\z/", "1\n", true),
        (r"/^\h$/", r"/^[ \t]$/", "\t", true),
        (r"/^\R$/", r"/^(?:\r\n|\n|\r)$/", "\r\n", true),
        (r"/^\N$/s", r"/^[^\n]$/s", "\n", false),
        (r"/\e/", r"/\x1b/", "\x1b", true),
        (r"/\0/", r"/\x00/", "\0", true),
        (r"/[\b]/", r"/\x08/", "\x08", true),
        (r"/\Qa.\E/", r"/a\./", "ab", false),
        ("/a(?#comment)b/", "/ab/", "ab", true),
        ("/(?'name'a)/", "/(?<name>a)/", "a", true),
        (r"/^\p{L}$/", r"/^\p{L}$/u", "a", true),
    ] {
        assert_php(php, subject, expected);
        let refused = engine.check(php.as_bytes()).unwrap_err();
        assert!(refused.starts_with("Compilation failed: "), "{refused}");
        assert_eq!(
            run(&engine, rewritten, subject),
            Ok(expected),
            "{rewritten} on {subject:?}"
        );
    }
    for refused in [
        "/(?=a)/",
        "/(?!a)/",
        "/(?<=a)/",
        "/(?<!a)/",
        r"/(a)\1/",
        "/(a)(?1)/",
        "/(a)(?(1)b)/",
        "/[é]/",
        r"/^\w{1,255}$/u",
    ] {
        assert!(engine.check(refused.as_bytes()).is_err(), "{refused}");
    }
}

/// The second table of the porting page: what has another answer, and that the rewriting has PHP's.
#[test]
fn patterns_with_another_answer_and_what_to_write_instead() {
    let engine = RustRegex::new();
    for (php, rewritten, subject, expected) in [
        (r"/^\d+$/", Some(r"/^\d+\n?$/"), "12\n", true),
        (r"/\<a/", Some("/<a/"), "a", false),
        (r"/a\>/", Some("/a>/"), "a", false),
        ("/^a++a$/", None, "aa", false),
        ("/^[a&&b]$/", Some(r"/^[a\&b]$/"), "&", true),
        ("/^[a~~b]$/", Some(r"/^[a\~b]$/"), "~", true),
        ("/^[ a]$/x", Some(r"/^[\ a]$/x"), " ", true),
        (r"/^\v$/", Some(r"/^[\n\x0B\f\r]$/"), "\n", true),
        ("/^$/m", None, "a\n", false),
        ("/^é+$/", None, "éé", false),
        ("/^[[:alpha:]]$/u", Some(r"/^\p{L}$/u"), "é", true),
        (r"/^\w$/u", None, "²", true),
        (r"/^\w$/u", None, "\u{903}", false),
    ] {
        assert_php(php, subject, expected);
        assert_eq!(
            run(&engine, php, subject),
            Ok(!expected),
            "{php} on {subject:?}"
        );
        if let Some(rewritten) = rewritten {
            assert_eq!(
                run(&engine, rewritten, subject),
                Ok(expected),
                "{rewritten} on {subject:?}"
            );
        }
    }
    // the class `[+--]` is the range from `+` to `-` in PHP; written as characters
    assert_php("/^[+--]$/", ",", true);
    assert_eq!(run(&engine, "/^[+--]$/", ","), Ok(false));
    assert_eq!(run(&engine, r"/^[+\-]$/", "-"), Ok(true));
}

fn error(template: &str) -> twig::Error {
    let env = Environment::new(ArrayLoader::new([("index", template)]));
    env.render("index", context! { bad => &b"\xff"[..], open => "/(/" })
        .unwrap_err()
}

/// PHP's messages for the delimiters, the modifiers and the subject; the engine's own for the pattern.
#[test]
fn errors() {
    for (template, kind, message) in [
        (
            "{{ 'x' matches 'abc' }}",
            ErrorKind::Syntax,
            "Regexp \"abc\" passed to \"matches\" is not valid: Delimiter must not be alphanumeric, backslash, or \
             NUL byte.",
        ),
        (
            "{{ 'x' matches '/a' }}",
            ErrorKind::Syntax,
            "Regexp \"/a\" passed to \"matches\" is not valid: No ending delimiter '/' found.",
        ),
        (
            "{{ 'x' matches '{a' }}",
            ErrorKind::Syntax,
            "Regexp \"{a\" passed to \"matches\" is not valid: No ending matching delimiter '}' found.",
        ),
        (
            "{{ 'x' matches '/a/e' }}",
            ErrorKind::Syntax,
            "Regexp \"/a/e\" passed to \"matches\" is not valid: Unknown modifier 'e'.",
        ),
        (
            "{{ 'x' matches '' }}",
            ErrorKind::Syntax,
            "Regexp \"\" passed to \"matches\" is not valid: Empty regular expression.",
        ),
        (
            "{% if false %}{{ 'x' matches '/ab(?=c)/' }}{% endif %}",
            ErrorKind::Syntax,
            "Regexp \"/ab(?=c)/\" passed to \"matches\" is not valid: Compilation failed: look-around, including \
             look-ahead and look-behind, is not supported at offset 2.",
        ),
        (
            "{{ 'x' matches open }}",
            ErrorKind::Runtime,
            "Regexp \"/(/\" passed to \"matches\" is not valid: Compilation failed: unclosed group at offset 0",
        ),
        (
            "{{ bad matches '/a/u' }}",
            ErrorKind::Runtime,
            "Regexp \"/a/u\" passed to \"matches\" failed: Malformed UTF-8 characters, possibly incorrectly encoded.",
        ),
    ] {
        let error = error(template);
        assert_eq!(error.kind(), kind, "{template}");
        assert_eq!(error.raw_message(), message, "{template}");
    }
}

/// Groups nest up to a limit whose compilation fits the stack the engine makes sure of, on any thread: a lower one
/// where the stack cannot grow, on a thread that has what the engine expects.
#[test]
fn nesting_is_bounded() {
    std::thread::Builder::new()
        .stack_size(if GROWS { 128 * 1024 } else { 1 << 20 })
        .spawn(|| {
            let limit = if GROWS { 64 } else { 20 };
            let engine = RustRegex::new();
            let nested = |depth: usize, open: &str, close: &str| {
                format!("/{}a{}/iu", open.repeat(depth), close.repeat(depth))
            };
            // the ways to nest that take the most stack, as deep as the limit lets them
            for (open, close, depth) in [
                ("(", ")", limit),
                ("(", ")*", limit / 2),
                ("(", ")+?", limit / 2),
                ("(?:", ")*", limit / 2),
                ("(b|", "d)*", limit / 4),
            ] {
                let pattern = nested(depth, open, close);
                assert_eq!(run(&engine, &pattern, "a"), Ok(true), "{pattern}");
                let deeper = nested(depth + 1, open, close);
                assert!(engine.check(deeper.as_bytes()).is_err(), "{deeper}");
            }
            assert_eq!(
                engine.check(nested(limit + 1, "(", ")").as_bytes()),
                Err(format!(
                    "Compilation failed: exceed the maximum number of nested parentheses/brackets ({limit}) at offset {limit}"
                ))
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

/// Patterns made of data do not fill the memory, and a pattern dropped from the cache is compiled again.
#[test]
fn many_patterns() {
    let engine = RustRegex::new();
    for _ in 0..2 {
        for i in 0..RustRegex::CACHE_SIZE + 10 {
            assert_eq!(run(&engine, &format!("/^{i}$/"), &i.to_string()), Ok(true));
        }
    }
    // more than 1 MiB compiled
    for i in 40..43 {
        assert_eq!(run(&engine, &format!(r"/^\w{{1,{i}}}$/u"), "é"), Ok(true));
    }
}

/// A host's own engine checks the constant patterns and answers the operator.
#[test]
fn an_environment_uses_the_engine_it_is_given() {
    #[derive(Debug)]
    struct Literal;
    impl RegexEngine for Literal {
        fn check(&self, regexp: &[u8]) -> Result<(), String> {
            if regexp == b"no" {
                Err("Not that one".to_owned())
            } else {
                Ok(())
            }
        }
        fn is_match(&self, regexp: &[u8], subject: &[u8]) -> Result<bool, RegexError> {
            Ok(regexp == subject)
        }
    }
    let env = Environment::with_options(
        ArrayLoader::new([
            ("index", "{{ 'a' matches 'a' }}{{ 'a' matches '/a/' }}"),
            ("refused", "{{ 'a' matches 'no' }}"),
        ]),
        EnvironmentOptions {
            regex_engine: Arc::new(Literal),
            ..Default::default()
        },
    );
    assert_eq!(env.render("index", Array::new()).unwrap(), "10");
    assert_eq!(
        env.render("refused", Array::new())
            .unwrap_err()
            .raw_message(),
        "Regexp \"no\" passed to \"matches\" is not valid: Not that one."
    );
}

/// The feature compiles PCRE2 in; only `true_twig()` selects it.
#[cfg(feature = "true-twig")]
#[test]
fn true_twig_is_chosen_per_environment() {
    let loader = || ArrayLoader::new([("index", r"{{ 'aa' matches '/(.)\\1/' }}")]);
    let exact = Environment::with_options(loader(), EnvironmentOptions::true_twig());
    assert_eq!(exact.render("index", Array::new()).unwrap(), "1");
    let default = Environment::new(loader());
    assert_eq!(
        default
            .render("index", Array::new())
            .unwrap_err()
            .raw_message(),
        "Regexp \"/(.)\\1/\" passed to \"matches\" is not valid: Compilation failed: backreferences are not supported \
         at offset 3."
    );
}
