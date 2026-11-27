//! The nesting limit of the parser (a documented deviation: PHP Twig's parser recursion is bounded only by memory,
//! PHP's own parser by the 10,000 states of its stack). The parser grows its stack as it needs, so every case runs
//! on a thread of 1 MiB, the stack of the Windows main thread.

use twig::Source;
use twig::deprecation::Deprecation;
use twig::extension::ExtensionSet;
use twig::parser::{DEFAULT_MAX_NESTING_LEVEL, Parser};

use super::support::parser_set;
use super::tags::tag_set;

/// Runs `f` on a thread of 1 MiB.
fn on_small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap()
}

fn parse(set: &ExtensionSet, code: &str, max: Option<usize>) -> Result<(), String> {
    let mut deprecations: Vec<Deprecation> = Vec::new();
    let source = Source::new(code, "index");
    let stream = set
        .lexer(Default::default())
        .tokenize(&source, &mut deprecations)
        .map_err(|e| e.to_string())?;
    let mut parser = Parser::new(set, stream, &mut deprecations);
    if let Some(max) = max {
        parser.set_max_nesting_level(max);
    }
    parser
        .parse(None, false)
        .map(drop)
        .map_err(|e| e.to_string())
}

fn parens(n: usize) -> String {
    format!("{{{{ {}1{} }}}}", "(".repeat(n), ")".repeat(n))
}

fn chain(n: usize) -> String {
    format!("{{{{ {} }}}}", vec!["x"; n].join(" ~ "))
}

fn limit_error(max: usize) -> String {
    format!("Maximum nesting level of {max} reached in \"index\" at line 1.")
}

#[test]
fn nested_expressions_stop_at_the_limit() {
    on_small_stack(|| {
        let set = parser_set();
        // the body and the print statement's expression take one level each
        assert_eq!(
            parse(&set, &parens(DEFAULT_MAX_NESTING_LEVEL - 2), None),
            Ok(())
        );
        let message = limit_error(DEFAULT_MAX_NESTING_LEVEL);
        assert_eq!(
            parse(&set, &parens(DEFAULT_MAX_NESTING_LEVEL - 1), None),
            Err(message.clone())
        );
        assert_eq!(parse(&set, &parens(100_000), None), Err(message));
        let deep = format!("{{{{ {}1 }}}}", "-".repeat(100_000));
        assert!(
            parse(&set, &deep, None)
                .unwrap_err()
                .starts_with("Maximum nesting level")
        );
        let deep = format!("{{{{ {}1{} }}}}", "[".repeat(100_000), "]".repeat(100_000));
        assert!(
            parse(&set, &deep, None)
                .unwrap_err()
                .starts_with("Maximum nesting level")
        );
    });
}

#[test]
fn chains_built_without_recursion_count_too() {
    on_small_stack(|| {
        let set = parser_set();
        // a chain of n operands is a tree n levels high, under the body
        assert_eq!(
            parse(&set, &chain(DEFAULT_MAX_NESTING_LEVEL - 1), None),
            Ok(())
        );
        assert_eq!(
            parse(&set, &chain(DEFAULT_MAX_NESTING_LEVEL), None),
            Err(limit_error(DEFAULT_MAX_NESTING_LEVEL))
        );
        assert_eq!(
            parse(&set, &chain(100_000), None),
            Err(limit_error(DEFAULT_MAX_NESTING_LEVEL))
        );
        // chains under chains (in parentheses) add up
        let nested = format!(
            "{{{{ ({}) ~ {} }}}}",
            vec!["x"; 60].join(" ~ "),
            vec!["x"; 40].join(" ~ ")
        );
        assert_eq!(parse(&set, &nested, Some(102)), Ok(()));
        assert_eq!(parse(&set, &nested, Some(101)), Err(limit_error(101)));
        // filters and attributes
        let filters = format!("{{{{ x{} }}}}", "|upper".repeat(100));
        assert_eq!(parse(&set, &filters, Some(102)), Ok(()));
        assert_eq!(parse(&set, &filters, Some(101)), Err(limit_error(101)));
        let attributes = format!("{{{{ x{} }}}}", ".y".repeat(100));
        assert_eq!(parse(&set, &attributes, Some(102)), Ok(()));
        assert_eq!(parse(&set, &attributes, Some(101)), Err(limit_error(101)));
        // the concatenations of an interpolated string
        let string = format!("{{{{ \"{}\" }}}}", "#{x}".repeat(100));
        assert_eq!(parse(&set, &string, Some(102)), Ok(()));
        assert_eq!(parse(&set, &string, Some(101)), Err(limit_error(101)));
    });
}

#[test]
fn the_limit_is_configurable() {
    on_small_stack(|| {
        let set = parser_set();
        assert_eq!(parse(&set, &parens(500), Some(1000)), Ok(()));
        assert_eq!(parse(&set, "{{ ((1)) }}", Some(3)), Err(limit_error(3)));
    });
}

#[test]
fn nested_tags_count_too() {
    on_small_stack(|| {
        let set = tag_set();
        let blocks = |n: usize| {
            format!(
                "{}x{}",
                (0..n)
                    .map(|i| format!("{{% block b{i} %}}"))
                    .collect::<String>(),
                "{% endblock %}".repeat(n)
            )
        };
        assert!(
            parse(&set, &blocks(200), Some(128))
                .unwrap_err()
                .starts_with("Maximum nesting level of 128 reached")
        );
        assert_eq!(parse(&set, &blocks(50), Some(128)), Ok(()));
        // nested deeper than PHP compiles `if` tags (1,662)
        let ifs = format!(
            "{}x{}",
            "{% if x %}".repeat(3000),
            "{% endif %}".repeat(3000)
        );
        assert_eq!(parse(&set, &ifs, None), Ok(()));
        let ifs = format!(
            "{}x{}",
            "{% if x %}".repeat(DEFAULT_MAX_NESTING_LEVEL),
            "{% endif %}".repeat(DEFAULT_MAX_NESTING_LEVEL)
        );
        assert!(parse(&set, &ifs, None).unwrap_err().starts_with(&format!(
            "Maximum nesting level of {DEFAULT_MAX_NESTING_LEVEL} reached"
        )));
        // the filters of `apply`
        let apply = format!(
            "{{% apply {} %}}x{{% endapply %}}",
            vec!["upper"; 100].join("|")
        );
        assert_eq!(parse(&set, &apply, Some(101)), Ok(()));
        assert_eq!(parse(&set, &apply, Some(100)), Err(limit_error(100)));
    });
}
