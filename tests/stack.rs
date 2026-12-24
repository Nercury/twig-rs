//! Stack safety: no template, template data or host data overflows the native stack. A Rust stack overflow aborts the
//! whole process, so every case runs on a thread of 1 MiB (the stack of the Windows main thread; Rust gives spawned
//! threads 2 MiB), where each of them would have overflowed before the parser, the node visitors, the code generator,
//! the VM and the value algorithms grew their stack (`twig::value::stack`). Expected outputs and errors are PHP Twig
//! 3.31.1's on PHP 8.5.13 (oracle), or the documented twig-rs limits (`reference/deviations.md`: "Nesting", "Recursion
//! depth", "Stack limits").

use std::sync::Arc;

use twig::escaper::DefaultStrategy;
use twig::extension::DebugExtension;
use twig::loader::ArrayLoader;
use twig::parser::DEFAULT_MAX_NESTING_LEVEL;
use twig::value::builtins::format::MAX_ENCODE_NESTING;
use twig::value::builtins::string::url::MAX_QUERY_DEPTH;
use twig::value::compare::{MAX_COMPARE_DEPTH, MAX_IDENTICAL_DEPTH};
use twig::value::object::ObjectBuilder;
use twig::value::{Array, Value};
use twig::{Environment, EnvironmentOptions};

/// Runs `f` on a thread of 1 MiB.
fn on_small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap()
}

fn env_with(templates: Vec<(&'static str, String)>, max_depth: usize) -> Environment {
    let env = Environment::with_options(
        ArrayLoader::new(templates),
        EnvironmentOptions {
            autoescape: DefaultStrategy::Disabled,
            debug: true,
            max_depth,
            ..Default::default()
        },
    );
    env.add_extension(Arc::new(DebugExtension::new())).unwrap();
    env
}

/// Renders `index` (with the other templates) on a thread of 1 MiB: the output or the error message.
fn render_with(
    templates: Vec<(&'static str, String)>,
    max_depth: usize,
    context: Array,
) -> Result<String, String> {
    on_small_stack(move || {
        env_with(templates, max_depth)
            .render("index", context)
            .map_err(|e| e.to_string())
    })
}

fn render(code: String) -> Result<String, String> {
    render_with(vec![("index", code)], 200, Array::new())
}

/// `{% set name = [] %}{% for i in 1..n %}{% set name = [name] %}{% endfor %}`: an array nested `n + 1` deep (the
/// innermost one empty).
fn build(name: &str, n: usize) -> String {
    format!(
        "{{% set {name} = [] %}}{{% for i in 1..{n} %}}{{% set {name} = [{name}] %}}{{% endfor %}}"
    )
}

fn wrapped(message: &str) -> String {
    format!(
        "An exception has been thrown during the rendering of a template (\"{message}\") in \"index\" at line 1."
    )
}

#[test]
fn deep_expressions_compile_and_render() {
    // 3,000 operands (PHP compiles up to 9,959 of them; compiling takes time quadratic in the depth of such chains)
    let chain = format!("{{{{ {} }}}}", vec!["(x ? 1 : 2)"; 3000].join(" ~ "));
    assert_eq!(render(chain), Ok("2".repeat(3000)));
    let filters = format!("{{{{ 'a'{} }}}}", "|upper".repeat(1000));
    assert_eq!(render(filters), Ok("A".to_owned()));
    let attributes = format!("[{{{{ x{} }}}}]", ".y".repeat(1000));
    assert_eq!(render(attributes), Ok("[]".to_owned()));
    let arrays = format!("{{{{ {}1{}|length }}}}", "[".repeat(1500), "]".repeat(1500));
    assert_eq!(render(arrays), Ok("1".to_owned()));
}

#[test]
fn deep_tags_compile_and_render() {
    // PHP compiles up to 1,662 nested `if` and 997 nested `for` tags
    let ifs = format!(
        "{}x{}",
        "{% if true %}".repeat(1500),
        "{% endif %}".repeat(1500)
    );
    assert_eq!(render(ifs), Ok("x".to_owned()));
    let fors = format!(
        "{}x{}",
        "{% for i in [1] %}".repeat(900),
        "{% endfor %}".repeat(900)
    );
    assert_eq!(render(fors), Ok("x".to_owned()));
}

#[test]
fn nesting_beyond_the_limit_is_an_error() {
    let limit = format!(
        "Maximum nesting level of {DEFAULT_MAX_NESTING_LEVEL} reached in \"index\" at line 1."
    );
    let chain = format!(
        "{{{{ {} }}}}",
        vec!["x"; DEFAULT_MAX_NESTING_LEVEL].join(" ~ ")
    );
    assert_eq!(render(chain), Err(limit.clone()));
    // PHP compiles any number of parentheses (they make no nodes): a documented deviation
    let parens = format!("{{{{ {}1{} }}}}", "(".repeat(20_000), ")".repeat(20_000));
    assert_eq!(render(parens), Err(limit.clone()));
    let ifs = format!(
        "{}x{}",
        "{% if true %}".repeat(20_000),
        "{% endif %}".repeat(20_000)
    );
    assert_eq!(render(ifs), Err(limit));
}

#[test]
fn template_recursion_stops_at_max_depth() {
    // each level is a macro call and an arrow function: about 20 KiB of stack in debug builds, 7.5 KiB optimized
    let macro_map = |n: usize| {
        format!(
            "{{% macro r(n) %}}{{% if n > 0 %}}{{{{ [n]|map(v => _self.r(v - 1))|join }}}}{{% endif %}}{{% endmacro %}}{{{{ _self.r({n}) }}}}."
        )
    };
    let render_depth = |code: String, max_depth: usize| {
        render_with(vec![("index", code)], max_depth, Array::new())
    };
    // 198 frames within the default limit of 200
    assert_eq!(render_depth(macro_map(99), 200), Ok(".".to_owned()));
    assert_eq!(
        render_depth(macro_map(150), 200),
        Err(wrapped(
            "Maximum template call depth of 200 reached (twig-rs limit)."
        ))
    );
    // a raised limit is bounded by memory only
    assert_eq!(render_depth(macro_map(3000), 10_000), Ok(".".to_owned()));
    let include = "{% set n = n ?? 3000 %}{% if n > 0 %}{% include 'index' with {n: n - 1} %}{% else %}.{% endif %}";
    assert_eq!(render_depth(include.to_owned(), 10_000), Ok(".".to_owned()));
    let block = "{% set n = 3000 %}{% block b %}{% if n > 0 %}{% set n = n - 1 %}{{ block('b') }}{% else %}.{% endif %}{% endblock %}";
    assert_eq!(render_depth(block.to_owned(), 10_000), Ok(".".to_owned()));
}

#[test]
fn walks_up_a_cycle_of_parents_stop_at_max_depth() {
    // PHP recurses until it runs out of memory
    let templates = vec![
        (
            "index",
            "{% extends 'b' %}{% set x = block('nope') is defined %}".to_owned(),
        ),
        ("b", "{% extends 'index' %}".to_owned()),
    ];
    assert_eq!(
        render_with(templates, 200, Array::new()),
        Err(wrapped(
            "Maximum template call depth of 200 reached (twig-rs limit)."
        ))
    );
}

#[test]
fn deep_arrays_built_by_templates() {
    let a = build("a", 100_000);
    // printed, measured, merged, encoded and dropped at the end of the render
    assert_eq!(render(format!("{a}{{{{ a|length }}}}")), Ok("1".to_owned()));
    assert_eq!(render(format!("{a}{{{{ a }}}}")), Ok("Array".to_owned()));
    assert_eq!(
        render(format!("{a}{{{{ a|merge(a)|length }}}}")),
        Ok("2".to_owned())
    );
    assert_eq!(
        render(format!(
            "{a}{{{{ a|json_encode is same as(false) ? 'false' : 'string' }}}}|{{{{ a|json_encode(0, 1000000) is same as(false) ? 'false' : 'string' }}}}"
        )),
        Ok("false|false".to_owned())
    );
}

#[test]
fn deep_arrays_compare_up_to_where_php_does() {
    let pair = |n: usize| format!("{}{}", build("a", n), build("b", n));
    let error = Err(wrapped("Maximum call stack size reached during comparison"));
    assert_eq!(
        render(format!(
            "{}{{{{ a == b ? 1 : 0 }}}}",
            pair(MAX_COMPARE_DEPTH)
        )),
        Ok("1".to_owned())
    );
    assert_eq!(
        render(format!(
            "{}{{{{ a == b ? 1 : 0 }}}}",
            pair(MAX_COMPARE_DEPTH + 1)
        )),
        error
    );
    assert_eq!(
        render(format!(
            "{}{{{{ [a, b]|sort|length }}}}",
            pair(MAX_COMPARE_DEPTH + 1)
        )),
        error
    );
    assert_eq!(
        render(format!(
            "{}{{{{ a in [b] ? 1 : 0 }}}}",
            pair(MAX_COMPARE_DEPTH + 1)
        )),
        error
    );
    assert_eq!(
        render(format!("{}{{{{ [a, b]|sort|length }}}}", pair(5000))),
        Ok("2".to_owned())
    );
    let same = |n: usize| render(format!("{}{{{{ a is same as(b) ? 1 : 0 }}}}", pair(n)));
    assert_eq!(same(MAX_IDENTICAL_DEPTH), Ok("1".to_owned()));
    assert_eq!(same(MAX_IDENTICAL_DEPTH + 1), error);
}

#[test]
fn deep_arrays_encode_up_to_where_php_does() {
    let json = |n: usize| {
        render(format!(
            "{}{{{{ a|json_encode(0, 1000000)|length }}}}",
            build("a", n)
        ))
    };
    // nested `n + 1` deep: `[` and `]` around each level
    assert_eq!(
        json(MAX_ENCODE_NESTING - 1),
        Ok((2 * MAX_ENCODE_NESTING).to_string())
    );
    assert_eq!(json(MAX_ENCODE_NESTING), Ok("0".to_owned()));
    let query = |n: usize| render(format!("{}[{{{{ a|url_encode }}}}]", build("a", n)));
    assert_eq!(query(MAX_QUERY_DEPTH - 1), Ok("[]".to_owned()));
    assert_eq!(
        query(MAX_QUERY_DEPTH),
        Err(wrapped("Maximum call stack size reached."))
    );
}

#[test]
fn deep_arrays_dump() {
    // 2,000 levels: about 12 MB of output
    let n = 2000;
    let output = render(format!("{}{{{{ dump(a) }}}}", build("a", n))).unwrap();
    let mut value = Value::Array(Array::new());
    for _ in 0..n {
        value = Value::Array(Array::from_values([value]));
    }
    let expected = twig::value::dump::var_dump(&value, &mut twig::value::Ignore).unwrap();
    assert_eq!(output.as_bytes(), expected.as_bytes());
    assert!(output.starts_with("array(1) {\n  [0]=>\n  array(1) {\n    [0]=>\n"));
}

#[cfg(feature = "serde")]
#[test]
fn deep_host_data_through_serde() {
    on_small_stack(|| {
        // serde_json's own reader stops at 128 levels; a host can build deeper values
        let mut json = serde_json::Value::Array(Vec::new());
        for _ in 0..100_000 {
            json = serde_json::Value::Array(vec![json]);
        }
        let deep = twig::to_value(&json).unwrap();
        // serde_json drops its values recursively: not this test's concern
        std::mem::forget(json);
        let env = env_with(
            vec![("index", "{{ a|length }}|{{ a|first|length }}".to_owned())],
            200,
        );
        let mut context = Array::new();
        context.insert("a", deep.clone());
        assert_eq!(env.render("index", context).unwrap(), "1|1");
        drop(deep);
    });
}

#[test]
fn deep_host_data() {
    on_small_stack(|| {
        // arrays and objects nested by the host, dropped
        let mut array = Value::Array(Array::new());
        for _ in 0..1_000_000 {
            array = Value::Array(Array::from_values([array]));
        }
        drop(array);
        let mut object = Value::Null;
        for i in 0..100_000 {
            object = Value::Object(
                ObjectBuilder::new("Node")
                    .property("id", i)
                    .property("child", object)
                    .build(),
            );
        }
        let env = env_with(vec![("index", "{{ o.child.child.id }}".to_owned())], 200);
        let mut context = Array::new();
        context.insert("o", object.clone());
        assert_eq!(env.render("index", context).unwrap(), "99997");
        drop(object);
    });
}
