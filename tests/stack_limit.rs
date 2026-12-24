//! Deep nesting on a thread of 1 MiB, by scenario and depth. Where the engine grows the stack
//! (`twig::value::stack::GROWS`) all of them work. Where it cannot (a target without stack switching, or any target
//! built with `--cfg twig_no_stack_switching`) a scenario works or ends with an error, and never overflows the stack,
//! which would abort the process and this test with it.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use twig::escaper::DefaultStrategy;
use twig::extension::DebugExtension;
use twig::extension::TwigFunction;
use twig::extension::{CoreExtension, ExtensionSet};
use twig::loader::{ArrayLoader, ChainLoader, FilesystemLoader, Loader};
use twig::parser::ParseContext;
use twig::runtime::{SandboxExtension, SecurityPolicy, SourcePolicyInterface};
use twig::value::object::{ArrayObject, CallArgs, FetchMode, ObjectBuilder};
use twig::value::stack::{GROWS, with_stack_size};
use twig::value::{Array, PhpError, Value};
use twig::{Environment, EnvironmentOptions, Error, Result as TwigResult, Source};

/// The nesting real templates need (research/pure-rust.md §2.2: at most 32 levels in 13,980 templates): this works on
/// every target, also in debug builds.
const NEEDED: usize = 35;

/// How deep the scenarios go (`tests/stack.rs` goes deeper where the stack grows).
const DEPTHS: &[usize] = if GROWS {
    &[1, NEEDED / 2, NEEDED, 600]
} else {
    &[1, NEEDED / 2, NEEDED, 60, 100, 200, 400, 1000, 3000]
};

/// Runs `f` with `used` bytes of the thread's stack used.
fn below<T>(used: usize, f: impl FnOnce() -> T) -> T {
    #[inline(never)]
    fn down<T>(top: usize, used: usize, f: impl FnOnce() -> T) -> T {
        let frame = std::hint::black_box([0u8; 1024]);
        let result = if top - (&raw const frame) as usize >= used {
            f()
        } else {
            down(top, used, f)
        };
        std::hint::black_box(&frame);
        result
    }
    let top = 0u8;
    down((&raw const top) as usize, used, f)
}

/// Runs `f` on a thread of 1 MiB of which the host has used 240 KiB: the engine takes a thread to have 768 KiB left.
fn on_used_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    on_stack(1 << 20, || below(240 * 1024, f))
}

/// Runs `f` on a thread of `size` bytes.
fn on_stack<T: Send + 'static>(size: usize, f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(size)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap()
}

/// What a scenario is rendered with.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// No escaping.
    Plain,
    /// HTML escaping, debug mode, and the sandbox extension: every visitor runs, and every value is checked.
    Everything,
}

fn environment(code: &str, mode: Mode, max_depth: usize) -> Environment {
    let env = Environment::with_options(
        ArrayLoader::new([("index", code.to_owned())]),
        EnvironmentOptions {
            autoescape: match mode {
                Mode::Plain => DefaultStrategy::Disabled,
                Mode::Everything => DefaultStrategy::html(),
            },
            debug: true,
            max_depth,
            ..Default::default()
        },
    );
    env.add_extension(Arc::new(DebugExtension::new())).unwrap();
    if mode == Mode::Everything {
        env.add_extension(Arc::new(SandboxExtension::new(
            Arc::new(SecurityPolicy::new()),
            false,
        )))
        .unwrap();
    }
    // `again(n)`: renders the template again from inside a render
    env.add_function(TwigFunction::from_fn(
        "again",
        ["n".into()],
        |call, args| {
            let mut context = Array::new();
            context.insert("n", args[0].clone());
            call.env()
                .render("index", context)
                .map_err(|error| PhpError::error(error.to_string()).into())
        },
    ))
    .unwrap();
    env
}

/// Whether `error` is one that ends a recursion where the stack does not grow.
fn is_limit(error: &str) -> bool {
    // of a chain of `__toString()` calls each fails its return type
    error.contains("Maximum call stack size")
        || error.contains("Wrap::__toString(): Return value must be of type string")
}

/// Renders `code` with the context `values` makes, on 1 MiB: `expected`, or a limit where the stack does not grow.
fn check(
    name: &str,
    n: usize,
    code: String,
    values: impl Fn() -> Vec<(&'static str, Value)> + Send + Clone + 'static,
    expected: &str,
) {
    // a level of these is two or three calls inside each other
    let heavy = matches!(
        name,
        "arrow functions" | "macro through map" | "render" | "filter chain"
    );
    let needed = if heavy { NEEDED / 3 } else { NEEDED };
    for mode in [Mode::Plain, Mode::Everything] {
        // Twig's sandbox copies both at every level: compiling them takes exponential time, as in PHP
        if mode == Mode::Everything && n > 10 && matches!(name, "ternaries" | "subscripts") {
            continue;
        }
        let (code, values) = (code.clone(), values.clone());
        let result = on_used_stack(move || {
            let mut context = Array::new();
            context.insert("t", true);
            for (key, value) in values() {
                context.insert(key, value);
            }
            environment(&code, mode, 100_000)
                .render("index", context)
                .map_err(|error| error.to_string())
        });
        match result {
            Ok(output) => assert_eq!(output, expected, "{name}, {n} levels"),
            Err(error) => assert!(
                !GROWS && n > needed && is_limit(&error),
                "{name}, {n} levels: {}",
                &error[..error.len().min(400)]
            ),
        }
    }
}

fn no_values() -> Vec<(&'static str, Value)> {
    Vec::new()
}

#[test]
fn nested_syntax() {
    for &n in DEPTHS {
        let nested = |open: &str, inner: &str, close: &str| {
            format!("{}{inner}{}", open.repeat(n), close.repeat(n))
        };
        let cases: Vec<(&str, String, String)> = vec![
            (
                "parentheses",
                format!("{{{{ {} }}}}", nested("(", "1", ")")),
                "1".into(),
            ),
            (
                "sequences",
                format!("{{{{ {}|length }}}}", nested("[", "1", "]")),
                "1".into(),
            ),
            (
                "mappings",
                format!("{{{{ {}|length }}}}", nested("{a: ", "1", "}")),
                "1".into(),
            ),
            (
                "not",
                format!("{{{{ {}t ? 1 : 0 }}}}", "not not ".repeat(n)),
                "1".into(),
            ),
            (
                "minus",
                format!("{{{{ {}1 }}}}", "- -".repeat(n)),
                "1".into(),
            ),
            (
                "concatenation",
                format!("{{{{ {} }}}}", vec!["t"; n + 1].join(" ~ ")),
                "1".repeat(n + 1),
            ),
            (
                "right operands",
                format!("{{{{ {} }}}}", nested("(t ~ ", "t", ")")),
                "1".repeat(n + 1),
            ),
            (
                "or",
                format!("{{{{ ({}) ? 1 : 0 }}}}", vec!["t"; n + 1].join(" or ")),
                "1".into(),
            ),
            (
                "ternaries",
                format!("{{{{ {} }}}}", nested("(t ? ", "'x'", " : 0)")),
                "x".into(),
            ),
            (
                "filters",
                format!("{{{{ 'a'{} }}}}", "|upper".repeat(n)),
                "A".into(),
            ),
            (
                "attributes",
                format!("[{{{{ t{} }}}}]", ".y".repeat(n)),
                "[]".into(),
            ),
            (
                "subscripts",
                format!("[{{{{ t{} }}}}]", "[0]".repeat(n)),
                "[]".into(),
            ),
            (
                "calls",
                format!("{{{{ {} }}}}", nested("max(0, ", "1", ")")),
                "1".into(),
            ),
            (
                "interpolation",
                format!("{{{{ \"{}\" }}}}", "#{t}".repeat(n)),
                "1".repeat(n),
            ),
            (
                "arrow functions",
                format!("{{{{ {}|length }}}}", nested("[1]|map(v => ", "[1]", ")")),
                "1".into(),
            ),
            ("if", nested("{% if t %}", "x", "{% endif %}"), "x".into()),
            (
                "for",
                nested("{% for i in [1] %}", "x", "{% endfor %}"),
                "x".into(),
            ),
            (
                "with",
                nested("{% with %}", "x", "{% endwith %}"),
                "x".into(),
            ),
            (
                "set",
                nested("{% set s %}", "x", "{% endset %}"),
                String::new(),
            ),
            (
                "apply",
                nested("{% apply upper %}", "x", "{% endapply %}"),
                "X".into(),
            ),
            (
                "blocks",
                format!(
                    "{}x{}",
                    (0..n)
                        .map(|i| format!("{{% block b{i} %}}"))
                        .collect::<String>(),
                    "{% endblock %}".repeat(n)
                ),
                "x".into(),
            ),
            (
                "macro defaults",
                format!(
                    "{{% macro m(a = {}) %}}{{{{ a|length }}}}{{% endmacro %}}{{{{ _self.m() }}}}",
                    nested("[", "1", "]")
                ),
                "1".into(),
            ),
            (
                "embed",
                format!(
                    "{}{}",
                    "{% embed 'index' only %}{% block b %}".repeat(n),
                    "{% endblock %}{% endembed %}".repeat(n)
                ),
                "?".into(),
            ),
        ];
        for (name, code, expected) in cases {
            if name == "embed" {
                // embeds itself without end: it only has to compile, or not to
                let result = on_used_stack(move || {
                    environment(&code, Mode::Everything, 100)
                        .load("index")
                        .map(drop)
                        .map_err(|error| error.to_string())
                });
                assert!(
                    match &result {
                        Ok(()) => true,
                        Err(error) => !GROWS && n > NEEDED / 2 && is_limit(error),
                    },
                    "{name}, {n} levels: {result:?}"
                );
                continue;
            }
            check(name, n, code, no_values, &expected);
        }
    }
}

#[test]
fn nested_template_calls() {
    for &n in DEPTHS {
        for (name, code) in [
            (
                "macro",
                "{% macro r(n) %}{% if n > 0 %}{{ _self.r(n - 1) }}{% else %}.{% endif %}{% endmacro %}{{ _self.r(NUM) }}",
            ),
            (
                "macro through map",
                "{% macro r(n) %}{% if n > 0 %}{{ [n]|map(v => _self.r(v - 1))|join|raw }}{% else %}.{% endif %}{% endmacro %}{{ _self.r(NUM) }}",
            ),
            (
                "include",
                "{% set n = n ?? NUM %}{% if n > 0 %}{% include 'index' with {n: n - 1} %}{% else %}.{% endif %}",
            ),
            (
                "include function",
                "{% set n = n ?? NUM %}{% if n > 0 %}{{ include('index', {n: n - 1}) }}{% else %}.{% endif %}",
            ),
            (
                "block",
                "{% set n = NUM %}{% block b %}{% if n > 0 %}{% set n = n - 1 %}{{ block('b') }}{% else %}.{% endif %}{% endblock %}",
            ),
            (
                "render",
                "{% set n = n ?? NUM %}{% if n > 0 %}{{ again(n - 1)|raw }}{% else %}.{% endif %}",
            ),
        ] {
            check(name, n, code.replace("NUM", &n.to_string()), no_values, ".");
        }
    }
}

/// An array nested `n + 1` deep.
fn nested_array(n: usize) -> Value {
    let mut value = Value::Array(Array::new());
    for _ in 0..n {
        value = Value::Array(Array::from_values([value]));
    }
    value
}

/// Objects nested `n` deep: `wrap` makes one around a value.
fn nested_object(n: usize, inner: Value, wrap: impl Fn(Value) -> Value) -> Value {
    (0..n).fold(inner, |value, _| wrap(value))
}

/// An object whose `__toString()` returns `inner`.
fn stringable(inner: Value) -> Value {
    ObjectBuilder::new("Wrap")
        .property("inner", inner)
        .stringable(|this, diag| this.read_property(b"inner", FetchMode::Read, diag))
        .build()
        .into()
}

/// An `IteratorAggregate` of one element.
fn aggregate(inner: Value) -> Value {
    Value::Object(ArrayObject::new(Array::from_values([inner])).into_ref())
}

/// What a template does with nested values: at the top level, and at the bottom of 20 nested macro calls.
#[test]
fn nested_values() {
    for &n in DEPTHS {
        for (name, expression, expected) in [
            ("==", "a == b ? 1 : 0", "1"),
            ("same as", "a is same as(b) ? 1 : 0", "1"),
            ("in", "a in [b] ? 1 : 0", "1"),
            ("sort", "[a, b]|sort|length", "2"),
            ("max", "max(a, b)|length", "1"),
            (
                "json_encode",
                "a|json_encode(0, 100000)|length > 1 ? 1 : 0",
                "1",
            ),
            ("url_encode", "a|url_encode|length", "0"),
            ("merge", "a|merge(b)|length", "2"),
            ("dump", "dump(a)|length > 10 ? 1 : 0", "1"),
            ("aggregates", "g|length", "1"),
            ("printed string", "s", "leaf"),
            ("objects ==", "p == q ? 1 : 0", "1"),
            ("filter", "c|filter(v => true)|length", "1"),
        ] {
            let values = move || {
                let node = |child: Value| {
                    ObjectBuilder::new("Node")
                        .property("child", child)
                        .build()
                        .into()
                };
                vec![
                    ("a", nested_array(n)),
                    ("b", nested_array(n)),
                    ("g", nested_object(n, Value::Int(1), aggregate)),
                    ("s", nested_object(n, Value::from("leaf"), stringable)),
                    ("p", nested_object(n, Value::Int(1), node)),
                    ("q", nested_object(n, Value::Int(1), node)),
                    ("c", aggregate(Value::Int(1))),
                ]
            };
            check(name, n, format!("{{{{ {expression} }}}}"), values, expected);
            let deep = format!(
                "{{% macro r(n, a, b, g, s, p, q, c) %}}{{% if n > 0 %}}{{{{ _self.r(n - 1, a, b, g, s, p, q, c) }}}}{{% else %}}{{{{ {expression} }}}}{{% endif %}}{{% endmacro %}}{{{{ _self.r(20, a, b, g, s, p, q, c) }}}}"
            );
            check(name, n, deep, values, expected);
        }
        // iterators around iterators, made by the template: two of them per filter
        check(
            "filter chain",
            n,
            format!(
                "{{% for i in 1..{n} %}}{{% set c = c|filter(v => true) %}}{{% endfor %}}{{% for v in c %}}{{{{ v }}}}{{% endfor %}}"
            ),
            || vec![("c", aggregate(Value::Int(1)))],
            "1",
        );
    }
}

/// What the host does with nested values, outside of a render.
#[test]
fn nested_values_of_the_host() {
    for n in [1, 100, 10_000, 100_000] {
        on_used_stack(move || {
            let (a, b) = (nested_array(n), nested_array(n));
            assert!(a == b);
            let text = format!("{a:?}");
            assert!(
                text.contains('{') && (!GROWS || text.len() > n),
                "{n} levels"
            );
            drop((a, b));
            // freed in the end: every object holds a handle of `alive`
            let alive = Arc::new(());
            let held = Arc::clone(&alive);
            let objects = nested_object(n, Value::Null, move |child| {
                let held = Arc::clone(&held);
                ObjectBuilder::new("Node")
                    .property("child", child)
                    .stringable(move |_, _| {
                        let _ = &held;
                        Ok(Value::Null)
                    })
                    .build()
                    .into()
            });
            assert_eq!(Arc::strong_count(&alive), n + 1);
            drop(objects);
            assert_eq!(Arc::strong_count(&alive), 1, "{n} levels");
            // arrays and objects in turn
            drop(nested_object(n, Value::Null, |child| {
                aggregate(Value::Array(Array::from_values([child])))
            }));
            let mut error = PhpError::error("first");
            for _ in 0..n {
                error = PhpError::error("next").with_previous(error);
            }
            assert!(format!("{error:?}").contains("next"));
            let mut error = twig::Error::runtime("first");
            for _ in 0..n.min(10_000) {
                error = twig::Error::runtime("next").with_previous(error);
            }
            assert!(format!("{error:#?}").contains("next"));
            drop(error);
        });
    }
}

/// A thread that has more stack than the engine takes a thread to have can say so.
#[test]
fn a_thread_of_known_size_goes_deeper() {
    let code = format!(
        "{}x{}",
        "{% if t %}".repeat(1000),
        "{% endif %}".repeat(1000)
    );
    let render = move || {
        let mut context = Array::new();
        context.insert("t", true);
        environment(&code, Mode::Everything, 200).render("index", context)
    };
    let output = on_stack(64 << 20, move || with_stack_size(60 << 20, render));
    assert_eq!(output.unwrap(), "x");
    // and one that has less is not overrun
    let result = on_stack(512 * 1024, || {
        with_stack_size(400 * 1024, || {
            let code = "{% macro r(n) %}{{ _self.r(n + 1) }}{% endmacro %}{{ _self.r(0) }}";
            environment(code, Mode::Plain, 1000)
                .render("index", Array::new())
                .unwrap_err()
                .to_string()
        })
    });
    assert!(result.contains("Maximum"), "{result}");
}

/// The chain of `n` attributes `t.y.y...`.
fn attributes(n: usize) -> String {
    format!("t{}", ".y".repeat(n))
}

/// A tree that a walk could only copy in part is an error, whatever function parses it: `default` copies its operand.
#[test]
fn a_tree_is_whole_or_an_error() {
    let mut wrong = Vec::new();
    for n in (20..1200).step_by(if cfg!(debug_assertions) { 7 } else { 20 }) {
        let code = format!("{{{{ {}|default(1) }}}}", attributes(n));
        let result = on_used_stack(move || {
            let mut extensions = ExtensionSet::new();
            extensions
                .add_extension(Arc::new(CoreExtension::new()))
                .unwrap();
            let context = ParseContext::new(extensions);
            context
                .parse_source(&Source::new(code, "index"), &mut Vec::new())
                .map(|tree| {
                    twig::ast::dump::dump_node(&tree)
                        .matches("GetAttrExpression")
                        .count()
                })
                .map_err(|error| error.to_string())
        });
        match result {
            Ok(count) if count == 2 * n => {}
            Err(error) if !GROWS && is_limit(&error) => {}
            other => wrong.push((n, other)),
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// `n` chained loaders around one that has `part`.
fn nested_loaders(n: usize) -> Arc<dyn Loader> {
    let part: Arc<dyn Loader> = Arc::new(ArrayLoader::new([("part", "PART")]));
    (0..n).fold(part, |loader, _| Arc::new(ChainLoader::new([loader])))
}

/// A loader that cannot say whether it has a template on the stack that is left is an error, not a missing template,
/// and its answer is not remembered.
#[test]
fn chained_loaders_answer_or_fail() {
    for n in [10, 100, 300, 1000, 3000] {
        for (code, expected) in [
            ("[{% include 'part' ignore missing %}]", "[PART]"),
            ("[{% include ['part', 'other'] %}]", "[PART]"),
            ("[{{ include('part', ignore_missing = true) }}]", "[PART]"),
            ("[{{ source('part', ignore_missing = true) }}]", "[PART]"),
        ] {
            let loader: Arc<dyn Loader> = Arc::new(ChainLoader::new([
                Arc::new(ArrayLoader::new([("index", code), ("other", "OTHER")]))
                    as Arc<dyn Loader>,
                nested_loaders(n),
            ]));
            let again = Arc::clone(&loader);
            let render = |env: &Environment| {
                env.render("index", Array::new())
                    .map_err(|error| error.to_string())
            };
            let result =
                on_used_stack(move || render(&Environment::new(ChainLoader::new([loader]))));
            match result {
                Ok(output) => assert_eq!(output, expected, "{n} loaders"),
                Err(error) => assert!(!GROWS && n > 10 && is_limit(&error), "{n}: {error}"),
            }
            let output = on_stack(64 << 20, move || {
                with_stack_size(60 << 20, || {
                    render(&Environment::new(ChainLoader::new([again])))
                })
            });
            assert_eq!(output.unwrap(), expected, "{n} loaders, asked again");
        }
    }
}

/// Sandboxes the templates below `user`.
#[derive(Debug)]
struct ByPath;

impl SourcePolicyInterface for ByPath {
    fn enable_sandbox(&self, source: &Source) -> bool {
        source.path().replace('\\', "/").contains("/user/")
    }
}

/// A template is sandboxed by its path. The path is asked for when it is first needed, which a template can put off
/// until little stack is left.
#[test]
fn the_sandbox_holds_at_any_depth() {
    let dir = std::env::temp_dir().join(format!("twig-rs-stack-limit-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("user")).unwrap();
    std::fs::write(dir.join("user/a.twig"), "{% import 'user/b.twig' as b %}{% macro r(n, k, b) %}{% if n > 0 %}{{ _self.r(n - 1, k, b) }}{% elseif k > 0 %}{{ [1]|map(v => _self.r(0, k - 1, b))|join }}{% else %}{{ b.m() }}{% endif %}{% endmacro %}{{ _self.r(n, k, b) }}").unwrap();
    std::fs::write(
        dir.join("user/b.twig"),
        "{% macro m() %}{{ secret() }}{% endmacro %}",
    )
    .unwrap();
    let depths = if cfg!(debug_assertions) {
        60..110
    } else {
        175..235
    };
    let mut limits = 0;
    for k in [0, 1, 2, 5, 11] {
        for n in depths.clone() {
            let dir = dir.clone();
            let results = on_used_stack(move || {
                let files = FilesystemLoader::new([dir.to_str().unwrap()]).unwrap();
                let env = Environment::with_options(
                    ChainLoader::new([Arc::new(files) as Arc<dyn Loader>]),
                    EnvironmentOptions {
                        autoescape: DefaultStrategy::Disabled,
                        max_depth: 10_000,
                        ..Default::default()
                    },
                );
                let policy = SecurityPolicy::new();
                policy.set_allowed_tags(["macro", "if", "import"]);
                policy.set_allowed_filters(["map", "join"]);
                env.add_extension(Arc::new(SandboxExtension::with_source_policy(
                    Arc::new(policy),
                    false,
                    Arc::new(ByPath),
                    &mut Vec::new(),
                )))
                .unwrap();
                env.add_function(TwigFunction::from_fn("secret", [], |_, _| Ok("SECRET")))
                    .unwrap();
                [(n, k), (0, 0)].map(|(n, k)| {
                    env.render("user/a.twig", twig::context! { n => n, k => k })
                        .map_err(|error| error.to_string())
                })
            });
            let refused = |result: &Result<String, String>| matches!(result, Err(e) if e.contains("Function \"secret\" is not allowed"));
            let limit = matches!(&results[0], Err(e) if !GROWS && is_limit(e));
            limits += usize::from(limit);
            assert!(refused(&results[0]) || limit, "{n}, {k}: {results:?}");
            assert!(
                refused(&results[1]),
                "{n}, {k}, then at the top: {results:?}"
            );
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(limits > 0, !GROWS, "the depths are around the limit");
}

/// The first use of a helper of the engine at any depth, then one at the top. (The helpers of a process share what the
/// first use makes, so this looks at one depth: close to the limit.)
#[test]
fn a_helper_that_failed_works_later() {
    let code = "{% macro r(n) %}{% if n > 0 %}{{ _self.r(n - 1) }}{% else %}{{ size('abc') }}{% endif %}{% endmacro %}{{ _self.r(n) }}";
    let results = on_used_stack(move || {
        let env = environment(code, Mode::Plain, 10_000);
        env.add_function(TwigFunction::from_fn("size", ["v".into()], |call, args| {
            CoreExtension::length(call.env(), args[0].clone())
                .map_err(|error| PhpError::error(error.to_string()).into())
        }))
        .unwrap();
        (0..400)
            .rev()
            .map(|n| {
                env.render("index", twig::context! { n => n })
                    .map_err(|error| error.to_string())
            })
            .collect::<Vec<_>>()
    });
    for (n, result) in results.iter().rev().enumerate() {
        match result {
            Ok(output) => assert_eq!(output, "3", "{n} levels"),
            Err(error) => assert!(!GROWS && n > NEEDED && is_limit(error), "{n}: {error}"),
        }
    }
}

/// Patterns that take much stack to compile, at every depth where the stack runs low.
#[test]
fn patterns_compile_or_fail() {
    let groups = |n: usize| {
        let calls: String = (2..=n).map(|i| format!("(a(?{i}))")).collect();
        format!("/(?<=(?1)){calls}(a)/")
    };
    for (pattern, engines) in [
        (format!("/a{}/", "+".repeat(20)), 1),
        (format!("/{}a{}/u", "(?:".repeat(10), "){2,}".repeat(10)), 2),
        (format!("/{}a{}/", "(".repeat(100), ")".repeat(100)), 2),
        (groups(2400), 2),
        ("/(?:a?|b?){2000}/".to_owned(), 2),
        ("/(*sr:a){0,2000}/".to_owned(), 2),
        ("/a*(?:c*|d*){1000}b/".to_owned(), 2),
        ("/a/".to_owned(), 2),
    ] {
        for exact in [false, true] {
            if exact && (!cfg!(feature = "true-twig") || engines == 1) {
                continue;
            }
            for n in (0..260).step_by(if cfg!(debug_assertions) { 3 } else { 5 }) {
                let pattern = pattern.clone();
                // a new thread and environment: the pattern is compiled at the bottom
                let result = on_used_stack(move || {
                    let code = "{% macro r(n, p) %}{% if n > 0 %}{{ _self.r(n - 1, p) }}{% else %}{{ 'a' matches p ? 1 : 0 }}{% endif %}{% endmacro %}{{ _self.r(n, p) }}";
                    #[cfg(feature = "true-twig")]
                    let base = if exact {
                        EnvironmentOptions::true_twig()
                    } else {
                        EnvironmentOptions::default()
                    };
                    #[cfg(not(feature = "true-twig"))]
                    let base = EnvironmentOptions::default();
                    let options = EnvironmentOptions {
                        max_depth: 10_000,
                        ..base
                    };
                    Environment::with_options(ArrayLoader::new([("index", code)]), options)
                        .render("index", twig::context! { n => n, p => pattern })
                        .map_err(|error| error.to_string())
                });
                // the answer is not the point: it runs, or it is refused
                if let Err(error) = result {
                    assert!(
                        is_limit(&error) || error.contains("Compilation failed"),
                        "{n} levels: {error}"
                    );
                    assert!(pattern_is_refused(&error) || !GROWS, "{n} levels: {error}");
                }
            }
        }
    }
}

fn pattern_is_refused(error: &str) -> bool {
    error.contains("Compilation failed")
}

/// Counts the values that are alive.
fn held(inner: Value, alive: &Arc<()>) -> Value {
    let alive = Arc::clone(alive);
    ObjectBuilder::new("Node")
        .property("child", inner)
        .stringable(move |_, _| {
            let _ = &alive;
            Ok(Value::Null)
        })
        .build()
        .into()
}

/// Values too deep to be dropped where they are drop as soon as there is stack, not at the end of the thread's work.
#[test]
fn values_do_not_wait_for_the_end_of_a_thread() {
    on_stack(1 << 20, || {
        with_stack_size(900 * 1024, || {
            let env = environment("{{ o ? 'x' : '' }}", Mode::Plain, 200);
            for job in 0..5 {
                let alive = Arc::new(());
                let value = (0..5000).fold(Value::Null, |inner, _| held(inner, &alive));
                assert_eq!(
                    env.render("index", twig::context! { o => value }).unwrap(),
                    "x"
                );
                assert_eq!(Arc::strong_count(&alive), 1, "after job {job}");
            }
        });
    });
}

thread_local! {
    static KEPT: std::cell::RefCell<Vec<Value>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// What a thread-local of the host holds drops when the thread ends, with the thread-locals of the engine gone.
#[test]
fn values_of_a_thread_local_drop_with_the_thread() {
    for n in [100, 600, 5000, 50_000] {
        let alive = Arc::new(());
        let counter = Arc::clone(&alive);
        on_stack(1 << 20, move || {
            KEPT.with(|kept| kept.borrow_mut().push(Value::Null));
            // the engine has run on the thread, and has left drops for later
            drop((0..5000).fold(Value::Null, |inner, _| held(inner, &counter)));
            assert_eq!(
                environment("x", Mode::Plain, 200)
                    .render("index", Array::new())
                    .unwrap(),
                "x"
            );
            let value = (0..n).fold(Value::Null, |inner, _| held(inner, &counter));
            KEPT.with(|kept| kept.borrow_mut().push(value));
        });
        assert_eq!(Arc::strong_count(&alive), 1, "{n} levels");
    }
}

/// A panic of a drop loses nothing but the value that panicked, and the thread goes on.
#[test]
fn a_panic_while_values_drop_is_survived() {
    struct Panics;
    impl Drop for Panics {
        fn drop(&mut self) {
            if !std::thread::panicking() {
                panic!("in a drop");
            }
        }
    }
    let alive = Arc::new(());
    let counter = Arc::clone(&alive);
    on_stack(1 << 20, move || {
        let bomb = Arc::new(Panics);
        let bottom = ObjectBuilder::new("Bomb")
            .stringable(move |_, _| {
                let _ = &bomb;
                Ok(Value::Null)
            })
            .build()
            .into();
        let value = (0..5000).fold(bottom, |inner, _| held(inner, &counter));
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(value))).is_err());
        drop((0..5000).fold(Value::Null, |inner, _| held(inner, &counter)));
        assert_eq!(
            environment("x", Mode::Everything, 200)
                .render("index", Array::new())
                .unwrap(),
            "x"
        );
    });
    assert_eq!(Arc::strong_count(&alive), 1);
}

/// Methods of host objects that call each other, and closures.
#[test]
fn wrapped_host_objects() {
    for n in [1, 50, 500, 2000, 20_000] {
        let result = on_used_stack(move || {
            let object = (0..n).fold(Value::from("leaf"), |inner, _| {
                ObjectBuilder::new("Wrap")
                    .method("get", [], move |_, _, diag| match &inner {
                        Value::Object(object) => object.invoke_method("get", CallArgs::new(), diag),
                        leaf => Ok(leaf.clone()),
                    })
                    .build()
                    .into()
            });
            environment("{{ o.get }}", Mode::Plain, 200)
                .render("index", twig::context! { o => object })
                .map_err(|error| error.to_string())
        });
        match result {
            Ok(output) => assert_eq!(output, "leaf", "{n} objects"),
            Err(error) => assert!(!GROWS && n > 50 && is_limit(&error), "{n}: {error}"),
        }
    }
}

/// Errors that hold errors, printed in full and dropped.
#[test]
fn errors_in_errors() {
    for n in [1, 100, 2600, 20_000] {
        on_used_stack(move || {
            let chain = (0..n).fold(PhpError::error("first"), |error, _| {
                PhpError::error("next").with_previous(error)
            });
            if n < 5000 {
                assert!(format!("{chain:#?}").contains("next"));
            }
            assert!(format!("{chain:?}").contains("next"));
            drop((0..n).fold(PhpError::error("first"), |error, _| {
                PhpError::error("next").with_payload(Arc::new(error))
            }));
        });
    }
}

/// A thread too small for the engine gets an error for every template that nests, and no overflow.
#[test]
fn small_threads_that_say_so() {
    for left in [48, 100, 200, 260, 300, 500] {
        let result = on_stack((left + 64) * 1024, move || {
            with_stack_size(left * 1024, || {
                environment("{% if t %}{{ [1, 2]|join }}{% endif %}", Mode::Plain, 200)
                    .render("index", twig::context! { t => true })
                    .map_err(|error| error.to_string())
            })
        });
        match result {
            Ok(output) => assert_eq!(output, "12"),
            Err(error) => assert!(!GROWS && left <= 300 && is_limit(&error), "{left}: {error}"),
        }
    }
}

/// Sizes to say a thread has, so close to each other that every step of a small render is the one the stack ends at.
fn low_sizes() -> impl Iterator<Item = usize> {
    let (end, step) = if cfg!(debug_assertions) {
        (330, 320)
    } else {
        (285, 96)
    };
    // where the stack grows, the size is nothing to the engine
    (256 * 1024..end * 1024).step_by(if GROWS { 16 * 1024 } else { step })
}

/// Runs `f` with all the stack it can need, on a thread of [`on_stack`]`(64 << 20, ..)`.
fn at_the_top<T>(f: impl FnOnce() -> T) -> T {
    with_stack_size(60 << 20, f)
}

/// A loader as hosts write them: templates in a list, each with a path.
struct Files(Vec<(&'static str, String)>);

impl Files {
    fn code(&self, name: &str) -> TwigResult<&str> {
        let file = self.0.iter().find(|file| file.0 == name);
        file.map(|file| file.1.as_str())
            .ok_or_else(|| Error::loader(format!("Template \"{name}\" is not defined.")))
    }
}

impl Loader for Files {
    fn get_source_context(&self, name: &str) -> TwigResult<Source> {
        let path = format!("/srv/{name}");
        Ok(Source::with_path(self.code(name)?, name, path))
    }
    fn get_cache_key(&self, name: &str) -> TwigResult<Vec<u8>> {
        self.code(name).map(|_| name.into())
    }
    fn is_fresh(&self, name: &str, _: i64) -> TwigResult<bool> {
        self.code(name).map(|_| true)
    }
    fn exists(&self, name: &str) -> bool {
        self.code(name).is_ok()
    }
}

/// A loader that asks a chain and has its own words for what goes wrong, `exists()` included (as the guide's example,
/// `src/guide/loaders_and_reload.md`).
struct Theme(ChainLoader);

impl Theme {
    fn ask<T>(&self, name: &str, answer: TwigResult<T>) -> TwigResult<T> {
        answer.map_err(|_| Error::loader(format!("Template \"{name}\" is not in the theme.")))
    }
}

impl Loader for Theme {
    fn get_source_context(&self, name: &str) -> TwigResult<Source> {
        self.ask(name, self.0.get_source_context(name))
    }
    fn get_cache_key(&self, name: &str) -> TwigResult<Vec<u8>> {
        self.ask(name, self.0.get_cache_key(name))
    }
    fn is_fresh(&self, name: &str, time: i64) -> TwigResult<bool> {
        self.ask(name, self.0.is_fresh(name, time))
    }
    fn exists(&self, name: &str) -> bool {
        self.get_source_context(name).is_ok()
    }
}

/// A loader whose templates are the output of the templates of another environment.
struct Generated(Environment);

impl Loader for Generated {
    fn get_source_context(&self, name: &str) -> TwigResult<Source> {
        let code = self.0.render(name, Array::new())?;
        Ok(Source::with_path(code, name, format!("/srv/{name}")))
    }
    fn get_cache_key(&self, name: &str) -> TwigResult<Vec<u8>> {
        self.0.loader().get_cache_key(name)
    }
    fn is_fresh(&self, name: &str, time: i64) -> TwigResult<bool> {
        self.0.loader().is_fresh(name, time)
    }
    fn exists(&self, name: &str) -> bool {
        self.0.loader().exists(name)
    }
}

fn plain_options() -> EnvironmentOptions {
    EnvironmentOptions {
        autoescape: DefaultStrategy::Disabled,
        ..Default::default()
    }
}

/// An environment with `loader`, whose templates below `/user/` are sandboxed and may not call `secret()`.
fn sandboxed_by_path(loader: impl Loader + 'static) -> Environment {
    let env = Environment::with_options(loader, plain_options());
    let policy = SecurityPolicy::new();
    policy.set_allowed_tags(["macro", "import", "use", "include", "block"]);
    policy.set_allowed_functions(["block", "include", "source"]);
    env.add_extension(Arc::new(SandboxExtension::with_source_policy(
        Arc::new(policy),
        false,
        Arc::new(ByPath),
        &mut Vec::new(),
    )))
    .unwrap();
    env.add_function(TwigFunction::from_fn("secret", [], |_, _| Ok("SECRET")))
        .unwrap();
    env
}

fn shown(result: TwigResult<String>) -> String {
    match result {
        Ok(output) => format!("OK {output}"),
        Err(error) => format!("ERR {error}"),
    }
}

/// Whatever a loader of the host makes of the error of a stack that ends, the engine takes it neither for an answer nor
/// keeps it: a template is loaded, sandboxed and included as with much stack, or there is the error.
#[test]
fn loaders_of_the_host_cannot_hide_the_limit() {
    const REFUSED: &str = "Function \"secret\" is not allowed";
    let cases = [
        ("{% import 'user/lib' as lib %}{{ lib.m() }}", REFUSED),
        ("{% use 'user/blocks' %}{{ block('b') }}", REFUSED),
        ("{% include 'user/page' %}", REFUSED),
        ("[{% include ['theme', 'default'] %}]", "OK [THEME]"),
        ("[{{ include(['theme', 'default']) }}]", "OK [THEME]"),
        ("[{% include 'theme' ignore missing %}]", "OK [THEME]"),
        (
            "[{{ include('theme', ignore_missing = true) }}]",
            "OK [THEME]",
        ),
        (
            "[{{ source('theme', ignore_missing = true) }}]",
            "OK [THEME]",
        ),
    ];
    let files = |code: &str, raw: fn(&str) -> String| {
        Files(vec![
            ("index", raw(code)),
            (
                "user/lib",
                raw("{% macro m() %}{{ secret() }}{% endmacro %}"),
            ),
            (
                "user/blocks",
                raw("{% block b %}{{ secret() }}{% endblock %}"),
            ),
            ("user/page", raw("{{ secret() }}")),
            ("theme", raw("THEME")),
            ("default", raw("DEFAULT")),
        ])
    };
    let chain = |loader: Arc<dyn Loader>| ChainLoader::new([loader]);
    let loader = move |kind: &str, code: &str| -> Arc<dyn Loader> {
        let plain: fn(&str) -> String = |code| code.to_owned();
        match kind {
            "chain" => Arc::new(chain(Arc::new(files(code, plain)))),
            "theme" => Arc::new(Theme(chain(Arc::new(files(code, plain))))),
            "theme in a chain" => {
                Arc::new(chain(Arc::new(Theme(chain(Arc::new(files(code, plain)))))))
            }
            _ => Arc::new(Generated(Environment::with_options(
                files(code, |code| {
                    format!("{{% verbatim %}}{code}{{% endverbatim %}}")
                }),
                plain_options(),
            ))),
        }
    };
    std::thread::scope(|scope| {
        for kind in ["chain", "theme", "theme in a chain", "generated"] {
            let run = move || {
                for (code, expected) in cases {
                    let (mut limits, mut answers) = (0, 0);
                    for size in low_sizes() {
                        for loaded in [false, true] {
                            let env = at_the_top(|| sandboxed_by_path(chain(loader(kind, code))));
                            if loaded {
                                // what is left to do on a low stack is what a render does last, such as asking for a path
                                at_the_top(|| {
                                    for name in ["index", "user/lib", "user/page", "theme"] {
                                        env.load(name).unwrap();
                                    }
                                });
                            }
                            let low =
                                with_stack_size(size, || shown(env.render("index", Array::new())));
                            let later = at_the_top(|| shown(env.render("index", Array::new())));
                            let what = format!("{kind}, {code}, {size}, loaded: {loaded}");
                            if low.contains(expected) {
                                answers += 1;
                            } else {
                                assert!(!GROWS && is_limit(&low), "{what}: {low}");
                                limits += 1;
                            }
                            assert!(later.contains(expected), "{what}, at the top: {later}");
                        }
                    }
                    assert!(answers > 0 && (limits > 0) != GROWS, "{kind}, {code}");
                }
            };
            std::thread::Builder::new()
                .stack_size(64 << 20)
                .spawn_scoped(scope, run)
                .unwrap();
        }
    });
}

/// A template compiled from one path and moved to another before it runs: the path it has now decides, or nothing does.
#[test]
fn a_template_that_moved_is_not_trusted_for_its_old_path() {
    struct Moving(Arc<Mutex<&'static str>>);
    impl Loader for Moving {
        fn get_source_context(&self, name: &str) -> TwigResult<Source> {
            let path = format!("{}/{name}", self.0.lock().unwrap());
            Ok(Source::with_path("{{ secret() }}", name, path))
        }
        fn get_cache_key(&self, name: &str) -> TwigResult<Vec<u8>> {
            Ok(name.into())
        }
        fn is_fresh(&self, _: &str, _: i64) -> TwigResult<bool> {
            Ok(true)
        }
        fn exists(&self, _: &str) -> bool {
            true
        }
    }
    on_stack(64 << 20, || {
        for size in low_sizes() {
            let root = Arc::new(Mutex::new("/srv/system"));
            let moving: Arc<dyn Loader> = Arc::new(Moving(Arc::clone(&root)));
            let env = at_the_top(|| sandboxed_by_path(ChainLoader::new([moving])));
            let page = at_the_top(|| env.load("page").unwrap());
            *root.lock().unwrap() = "/srv/user";
            let low = with_stack_size(size, || shown(page.render(Array::new())));
            assert!(
                low.contains("is not allowed") || !GROWS && is_limit(&low),
                "{size}: {low}"
            );
            let later = at_the_top(|| shown(page.render(Array::new())));
            assert!(later.contains("is not allowed"), "{size}: {later}");
        }
    });
}

/// A value whose drop calls `f`.
fn dropping(inner: Value, f: impl Fn() + Send + Sync + 'static) -> Value {
    struct OnDrop<F: Fn()>(F);
    impl<F: Fn()> Drop for OnDrop<F> {
        fn drop(&mut self) {
            (self.0)();
        }
    }
    let on_drop = OnDrop(f);
    ObjectBuilder::new("Dropping")
        .property("child", inner)
        .stringable(move |_, _| {
            let _ = &on_drop;
            Ok(Value::Null)
        })
        .build()
        .into()
}

/// Values left for later drop at the end of what dropped them, not in the middle of something else: the host can hold a
/// lock there that their drop takes.
#[test]
fn values_left_for_later_stay_out_of_other_drops() {
    on_stack(2 << 20, || {
        let mut ran = 0;
        for size in low_sizes() {
            let slot = Arc::new(Mutex::new(Value::Null));
            let (dropped, blocked) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
            let env = with_stack_size(1 << 20, || {
                environment("{% do make() %}{% do keep() %}", Mode::Plain, 200)
            });
            let (s, d, b) = (
                Arc::clone(&slot),
                Arc::clone(&dropped),
                Arc::clone(&blocked),
            );
            env.add_function(TwigFunction::from_fn("make", [], move |_, _| {
                // more stack than `keep()` has below it: there is less to go on with here
                let frame = std::hint::black_box([0u8; 3000]);
                let value = (0..2000).fold(Value::Null, |inner, _| {
                    let (s, d, b) = (Arc::clone(&s), Arc::clone(&d), Arc::clone(&b));
                    dropping(inner, move || {
                        d.fetch_add(1, Ordering::Relaxed);
                        b.fetch_add(usize::from(s.try_lock().is_err()), Ordering::Relaxed);
                    })
                });
                drop(value);
                std::hint::black_box(&frame);
                Ok(Value::Null)
            }))
            .unwrap();
            let s = Arc::clone(&slot);
            env.add_function(TwigFunction::from_fn("keep", [], move |_, _| {
                for _ in 0..2 {
                    // the old value drops with the lock held
                    *s.lock().unwrap() = ObjectBuilder::new("Plain").build().into();
                }
                Ok(Value::Null)
            }))
            .unwrap();
            // (compiling takes more stack than the render does)
            with_stack_size(1 << 20, || env.load("index").unwrap());
            let result = with_stack_size(size, || env.render("index", Array::new()));
            ran += usize::from(result.is_ok());
            assert_eq!(blocked.load(Ordering::Relaxed), 0, "{size}");
            let dropped = dropped.load(Ordering::Relaxed);
            assert!(
                dropped == 2000 || dropped == 0 && result.is_err(),
                "{size}: {dropped}"
            );
        }
        assert!(ran > 0);
    });
}

/// What a host has said about its thread holds for the values that drop there later, and when the thread ends.
#[test]
fn small_threads_drop_deep_values() {
    for kib in [330, 512] {
        for how in ["after", "at the end"] {
            let alive = Arc::new(());
            let counter = Arc::clone(&alive);
            on_stack(kib * 1024, move || {
                KEPT.with(|kept| kept.borrow_mut().push(Value::Null));
                let value = (0..20_000).fold(Value::Null, |inner, _| held(inner, &counter));
                with_stack_size((kib - 30) * 1024, || {
                    let _ = environment("x", Mode::Plain, 200).render("index", Array::new());
                });
                match how {
                    "after" => drop(value),
                    _ => KEPT.with(|kept| kept.borrow_mut().push(value)),
                }
            });
            assert_eq!(Arc::strong_count(&alive), 1, "{kib} KiB, {how}");
        }
    }
}

/// A panic of a drop that was left for later does not meet another panic, which would end the process.
#[test]
fn a_drop_left_for_later_can_panic_while_the_host_panics() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    on_stack(2 << 20, || {
        for size in low_sizes().step_by(2) {
            let alive = Arc::new(());
            let counter = Arc::clone(&alive);
            let env = with_stack_size(1 << 20, || environment("{% do job() %}", Mode::Plain, 200));
            env.add_function(TwigFunction::from_fn(
                "job",
                [],
                move |_, _| -> Result<Value, twig::vm::Exception> {
                    let bottom = dropping(Value::Null, || panic!("in a drop"));
                    let value = (0..2000).fold(bottom, |inner, _| held(inner, &counter));
                    let _ = catch_unwind(AssertUnwindSafe(|| drop(value)));
                    panic!("in the function")
                },
            ))
            .unwrap();
            with_stack_size(1 << 20, || env.load("index").unwrap());
            let render = || {
                with_stack_size(size, || {
                    let _ = env.render("index", Array::new());
                });
            };
            let _ = catch_unwind(AssertUnwindSafe(render));
            // the next use of the thread drops what is left, and passes on the panic of it
            let _ = catch_unwind(|| with_stack_size(1 << 20, || ()));
            with_stack_size(1 << 20, || ());
            drop(env);
            assert_eq!(Arc::strong_count(&alive), 1, "{size}");
        }
    });
}

/// A function the host calls by itself has the stack of the caller, also where the engine would go on with a segment.
#[test]
fn functions_called_by_the_host_have_its_stack() {
    #[inline(never)]
    fn needs_two_mib(n: usize) -> usize {
        let frame = std::hint::black_box([1u8; 4096]);
        match n {
            0 => 0,
            _ => needs_two_mib(n - 1) + usize::from(std::hint::black_box(&frame)[0]),
        }
    }
    on_stack(8 << 20, || {
        let closure =
            twig::value::object::Closure::new(|_, _| Ok(Value::from(needs_two_mib(500) as i64)));
        let result = closure.invoke(CallArgs::new(), &mut Vec::new());
        assert!(matches!(result, Ok(Value::Int(500))));
        let object: Value = ObjectBuilder::new("Host")
            .method("go", [], |_, _, _| Ok(needs_two_mib(500) as i64))
            .build()
            .into();
        let Value::Object(object) = object else {
            unreachable!()
        };
        let result = object.invoke_method("go", CallArgs::new(), &mut Vec::new());
        assert!(matches!(result, Ok(Value::Int(500))));
    });
}
