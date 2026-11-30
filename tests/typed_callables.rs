//! Typed filters, functions and tests (`TwigFilter::typed` & co.): the conversions of the arguments, the errors, the
//! names and defaults of the parameters.
//!
//! The expectations of [`CASES`] come from the oracle (Twig 3.31.1 on PHP 8.5.13) rendering the same templates with
//! PHP closures of the same signatures registered under the same names (filters and tests name their input `$value`,
//! as twig-rs names it):
//!
//! ```php
//! $twig->addFilter(new TwigFilter('shout', function (string $value) { return strtoupper($value) . '!'; }));
//! $twig->addFilter(new TwigFilter('rep', function (string $value, int $times = 2, string $sep = '') {
//!     return implode($sep, array_fill(0, max($times, 0), $value));
//! }));
//! $twig->addFilter(new TwigFilter('ctx', function ($context, string $value) { return $value; }, ['needs_context' => true]));
//! $twig->addFilter(new TwigFilter('dyn_*', function ($a, string $value) { return $a . $value; }));
//! $twig->addFunction(new TwigFunction('str', function (string $n) { return $n; }));
//! $twig->addFunction(new TwigFunction('int', function (int $n) { return $n; }));
//! $twig->addFunction(new TwigFunction('float', function (float $n) { return $n; }));
//! $twig->addFunction(new TwigFunction('bool', function (bool $n) { return $n; }));
//! $twig->addFunction(new TwigFunction('nint', function (?int $n) { return $n; }));
//! $twig->addFunction(new TwigFunction('nstr', function (?string $n) { return $n; }));
//! $twig->addFunction(new TwigFunction('arr', function (array $n) { return count($n); }));
//! $twig->addFunction(new TwigFunction('values', function (array $n) { return array_values($n); }));
//! $twig->addFunction(new TwigFunction('two', function (string $a, int $b) { return $a . $b; }));
//! $twig->addFunction(new TwigFunction('flo', function (float $n = 1) { return $n; }));
//! $twig->addTest(new TwigTest('even_int', function (int $value) { return $value % 2 === 0; }));
//! ```
//!
//! with `strict_variables` off and the E_DEPRECATED/E_WARNING messages collected. PHP names a closure
//! `{closure:<file>:<line>}` and appends `, called in <compiled template> on line <n>` to the `TypeError`; twig-rs
//! writes `{closure}` without the suffix (reference/deviations.md), which the expectations below already reflect.

use std::sync::Arc;

use twig::extension::{Call, CallableParameter, ConstantValue, SandboxExtension};
use twig::runtime::{DiagnosticsPolicy, Notice, SecurityPolicy};
use twig::value::{ObjectRef, PhpError, PhpString};
use twig::{
    Array, ArrayLoader, Environment, Markup, ObjectBuilder, TwigFilter, TwigFunction, TwigTest,
    Value, context,
};

/// The data of a case.
#[derive(Clone, Copy)]
enum Data {
    Empty,
    Nan,
    Inf,
}

struct Case {
    template: &'static str,
    data: Data,
    /// The output, or the class and message of the error.
    expected: Result<&'static str, (&'static str, &'static str)>,
    /// The PHP warnings and deprecations, in order.
    deprecations: &'static [&'static str],
}

/// The environment of [`CASES`]: the Rust closures of the PHP closures in the module documentation.
fn env(template: &str) -> Environment {
    let env = Environment::new(ArrayLoader::new([("index", template)]));
    env.set_diagnostics_policy(DiagnosticsPolicy::Collect);
    env.add_filter(TwigFilter::typed("shout", |s: String| {
        s.to_ascii_uppercase() + "!"
    }))
    .unwrap();
    env.add_filter(
        TwigFilter::typed("rep", |s: String, times: i64, sep: String| {
            vec![s; usize::try_from(times).unwrap_or(0)].join(&sep)
        })
        .params([
            CallableParameter::optional("times", 2),
            CallableParameter::optional("sep", ""),
        ]),
    )
    .unwrap();
    env.add_filter(TwigFilter::typed("ctx", |s: String| s).needs_context())
        .unwrap();
    env.add_filter(TwigFilter::typed(
        "dyn_*",
        |call: &mut Call<'_>, s: String| {
            String::from_utf8_lossy(&call.dynamic_arguments()[0]).into_owned() + &s
        },
    ))
    .unwrap();
    env.add_function(TwigFunction::typed("str", |n: PhpString| n).params(["n"]))
        .unwrap();
    env.add_function(TwigFunction::typed("int", |n: i64| n).params(["n"]))
        .unwrap();
    env.add_function(TwigFunction::typed("float", |n: f64| n).params(["n"]))
        .unwrap();
    env.add_function(TwigFunction::typed("bool", |n: bool| n).params(["n"]))
        .unwrap();
    env.add_function(TwigFunction::typed("nint", |n: Option<i64>| n).params(["n"]))
        .unwrap();
    env.add_function(TwigFunction::typed("nstr", |n: Option<String>| n).params(["n"]))
        .unwrap();
    env.add_function(TwigFunction::typed("arr", |n: Array| n.len()).params(["n"]))
        .unwrap();
    env.add_function(TwigFunction::typed("values", |n: Vec<Value>| n).params(["n"]))
        .unwrap();
    env.add_function(
        TwigFunction::typed("two", |a: String, b: i64| format!("{a}{b}")).params(["a", "b"]),
    )
    .unwrap();
    env.add_function(
        TwigFunction::typed("flo", |n: f64| n).params([CallableParameter::optional("n", 1)]),
    )
    .unwrap();
    env.add_test(TwigTest::typed("even_int", |n: i64| n % 2 == 0))
        .unwrap();
    env
}

/// The notices as PHP's error handler sees them.
fn notices(env: &Environment) -> Vec<String> {
    env.take_notices()
        .into_iter()
        .map(|notice| match notice {
            Notice::Php(diagnostic) => diagnostic.message.to_string_lossy().into_owned(),
            Notice::Deprecation(deprecation) => deprecation.to_string(),
        })
        .collect()
}

#[test]
fn arguments_convert_like_typed_php_closure_parameters() {
    let mut failures = Vec::new();
    for case in CASES {
        let env = env(case.template);
        let data = match case.data {
            Data::Empty => Array::new(),
            Data::Nan => context! { x => f64::NAN },
            Data::Inf => context! { x => f64::INFINITY },
        };
        let actual = env
            .render("index", data)
            .map_err(|error| (error.class_name().to_owned(), error.message()));
        let expected = case
            .expected
            .map_err(|(class, message)| (class.to_owned(), message.to_owned()));
        let deprecations = notices(&env);
        if actual.as_ref().map(String::as_str) != expected.as_ref().map(|s| *s)
            || deprecations != case.deprecations
        {
            failures.push(format!(
                "{}\n  expected {expected:?} {:?}\n  actual   {actual:?} {deprecations:?}",
                case.template, case.deprecations
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A closure taking the `Call` first reads what Twig injects; a closure can return a `Result`, whose error is the
/// exception the template sees (a Twig error as it is, a PHP throwable wrapped).
#[test]
fn closures_with_the_call_and_fallible_closures() {
    let env = Environment::new(ArrayLoader::new([
        (
            "index",
            "{{ greet() }} {{ greet('Bob') }} {{ 'x'|charset }}",
        ),
        ("twig", "{{ 0|checked }}"),
        ("php", "{{ 3|checked }}|{{ 0|throws }}"),
    ]));
    let mut greet = TwigFunction::typed("greet", |call: &mut Call<'_>, name: Option<String>| {
        let user = call
            .context()
            .get_str(b"user")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        format!("Hello {}", name.or(user).unwrap_or_default())
    });
    greet
        .params([CallableParameter::optional("name", ConstantValue::Null)])
        .needs_context();
    env.add_function(greet).unwrap();
    env.add_filter(
        TwigFilter::typed("charset", |call: &mut Call<'_>, value: String| {
            format!("{value}:{}", call.charset())
        })
        .needs_charset(),
    )
    .unwrap();
    env.add_filter(TwigFilter::typed("checked", |n: i64| {
        if n == 0 {
            Err(twig::Error::runtime("Zero is not allowed."))
        } else {
            Ok(n * 2)
        }
    }))
    .unwrap();
    env.add_filter(TwigFilter::typed(
        "throws",
        |_: Value| -> Result<(), PhpError> { Err(PhpError::value_error("Nope.")) },
    ))
    .unwrap();
    assert_eq!(
        env.render("index", context! { user => "Alice" }).unwrap(),
        "Hello Alice Hello Bob x:UTF-8"
    );
    let error = env.render("twig", Array::new()).unwrap_err();
    assert_eq!(error.class_name(), "Twig\\Error\\RuntimeError");
    assert_eq!(
        error.message(),
        "Zero is not allowed in \"twig\" at line 1."
    );
    let error = env.render("php", Array::new()).unwrap_err();
    assert_eq!(
        error.message(),
        "An exception has been thrown during the rendering of a template (\"Nope.\") in \"php\" at line 1."
    );
}

/// Return types: `()` is `null`, maps are arrays, `Markup::html` values are safe, objects pass through.
#[test]
fn return_types_convert_into_values() {
    let env = Environment::new(ArrayLoader::new([(
        "index",
        "{{ nothing() is null ? 'null' }} {{ pairs()|json_encode }} {{ bold('<x>') }} {{ same(obj) is same as(obj) \
         ? 'same' }} {{ chars('ab')|join('-') }}",
    )]));
    env.add_function(TwigFunction::typed("nothing", || ()))
        .unwrap();
    env.add_function(TwigFunction::typed("pairs", || {
        std::collections::BTreeMap::from([("a", 1), ("b", 2)])
    }))
    .unwrap();
    env.add_function(TwigFunction::typed("bold", |s: String| {
        Markup::html(format!("<b>{}</b>", s.len()))
    }))
    .unwrap();
    env.add_function(TwigFunction::typed("same", |o: ObjectRef| o))
        .unwrap();
    env.add_function(TwigFunction::typed("chars", |s: String| {
        s.chars().collect::<Vec<char>>()
    }))
    .unwrap();
    let obj = ObjectBuilder::new("Thing").build();
    assert_eq!(
        env.render("index", context! { obj }).unwrap(),
        "null {&quot;a&quot;:1,&quot;b&quot;:2} <b>3</b> same a-b"
    );
}

/// Named arguments and defaults use the names of `params()`; unnamed parameters are `argN`, and the input of a filter
/// is renamed when a parameter is called `value`. Oracle: the closures `function (string $s, int $width = 2)`,
/// `function (string $arg1, int $arg2)` (`str_pad($s, $width, ' ', STR_PAD_LEFT)`) and `function (string $value_,
/// string $value)` (`is_safe: ['html']`).
#[test]
fn parameter_names_and_defaults() {
    let env = Environment::new(ArrayLoader::new([
        (
            "index",
            "{{ pad('a') }}|{{ pad('a', 3) }}|{{ pad(width: 2, s: 'b') }}|{{ 'v'|tag(value: 'p') }}",
        ),
        ("unnamed", "{{ pad2(arg1: 'x', arg2: 2) }}"),
        ("unknown", "{{ pad2('x', 2, s: 'x') }}"),
        ("missing", "{{ pad2() }}"),
    ]));
    env.add_function(
        TwigFunction::typed("pad", |s: String, width: i64| {
            format!("{s:>w$}", w = usize::try_from(width).unwrap_or(0))
        })
        .params(["s".into(), CallableParameter::optional("width", 2)]),
    )
    .unwrap();
    env.add_function(TwigFunction::typed("pad2", |s: String, width: i64| {
        format!("{s:>w$}", w = usize::try_from(width).unwrap_or(0))
    }))
    .unwrap();
    env.add_filter(
        TwigFilter::typed("tag", |input: String, value: String| {
            format!("<{value}>{input}")
        })
        .params(["value"])
        .is_safe(["html"]),
    )
    .unwrap();
    assert_eq!(env.render("index", Array::new()).unwrap(), " a|  a| b|<p>v");
    assert_eq!(env.render("unnamed", Array::new()).unwrap(), " x");
    assert_eq!(
        env.render("unknown", Array::new()).unwrap_err().message(),
        "Unknown argument \"s\" for function \"pad2(arg1, arg2)\" in \"unknown\" at line 1."
    );
    assert_eq!(
        env.render("missing", Array::new()).unwrap_err().message(),
        "Value for argument \"arg1\" is required for function \"pad2\" in \"missing\" at line 1."
    );
}

#[test]
#[should_panic(
    expected = "filter \"f\": 2 parameters given for a closure with 1 template parameters"
)]
fn too_many_parameter_names_panic() {
    TwigFilter::typed("f", |_: String, _: i64| "").params(["a", "b"]);
}

/// An `array` parameter with the default `[]` is the bucket of an `is_variadic` callable, as for the PHP closure
/// `function (string $value, array $args = []) { return $args; }` (oracle).
#[test]
fn array_parameters_collect_variadic_arguments() {
    let env = Environment::new(ArrayLoader::new([(
        "index",
        "{{ 'a'|tags|json_encode }}|{{ 'a'|tags('b', 'c')|json_encode }}|{{ 'a'|tags(x: 'b')|json_encode }}",
    )]));
    env.add_filter(
        TwigFilter::typed("tags", |_: String, args: Array| args)
            .params([CallableParameter::optional(
                "args",
                ConstantValue::Array(Vec::new()),
            )])
            .is_variadic(),
    )
    .unwrap();
    assert_eq!(
        env.render("index", Array::new()).unwrap(),
        "[]|[&quot;b&quot;,&quot;c&quot;]|{&quot;x&quot;:&quot;b&quot;}"
    );
}

/// In a sandbox, the arguments of parameters typed `int`, `float`, `bool` (or nullable ones) are not checked for
/// `__toString()` calls, as Twig's `CallableParameters::isStringCoercionSafe()` decides from the PHP types; the
/// arguments of `string` and untyped parameters are. Oracle: `new SecurityPolicy([], ['escape'], [], [], ['int_of',
/// 'str_of', 'any_of'])`, a sandbox for every template, the closures `function (?int $arg1)`, `function (string
/// $arg1)` and `function ($arg1)`, and an instance of `class Art { public function __toString(): string }`.
#[test]
fn scalar_typed_parameters_are_safe_from_string_coercion_in_the_sandbox() {
    let env = Environment::new(ArrayLoader::new([
        ("int", "{{ int_of(obj) }}"),
        ("str", "{{ str_of(obj) }}"),
        ("untyped", "{{ any_of(obj) }}"),
    ]));
    let policy = SecurityPolicy::new();
    policy.set_allowed_filters(["escape"]);
    policy.set_allowed_functions(["int_of", "str_of", "any_of"]);
    env.add_extension(SandboxExtension::new(Arc::new(policy), true))
        .unwrap();
    env.add_function(TwigFunction::typed("int_of", |n: Option<i64>| {
        n.unwrap_or(-1)
    }))
    .unwrap();
    env.add_function(TwigFunction::typed("str_of", |s: String| s))
        .unwrap();
    env.add_function(TwigFunction::typed("any_of", |_: Value| "ok"))
        .unwrap();
    let obj = || {
        ObjectBuilder::new("Art")
            .method("__toString", [], |_, _, _| Ok("art"))
            .build()
    };
    let error = env.render("int", context! { obj => obj() }).unwrap_err();
    assert_eq!(
        error.message(),
        "An exception has been thrown during the rendering of a template (\"{closure}(): Argument #1 ($arg1) must be of type ?int, Art given\") in \"int\" at line 1."
    );
    for name in ["str", "untyped"] {
        let error = env.render(name, context! { obj => obj() }).unwrap_err();
        assert_eq!(
            error.class_name(),
            r"Twig\Sandbox\SecurityNotAllowedMethodError"
        );
        assert_eq!(
            error.message(),
            format!(
                "Calling \"__tostring\" method on a \"Art\" object is not allowed in \"{name}\" at line 1."
            )
        );
    }
}

const CASES: &[Case] = &[
    Case {
        template: r#"{{ 'hey'|shout }}|{{ 1.5|shout }}|{{ true|shout }}|{{ false|shout }}|{{ 7|shout }}|{{ (0.1 + 0.2)|shout }}|{{ 1e25|shout }}|{{ -0.0|shout }}"#,
        data: Data::Empty,
        expected: Ok(r#"HEY!|1.5!|1!|!|7!|0.3!|1.0E+25!|0"#),
        deprecations: &[
            r#"Since twig/twig 3.21: As the "|" infix operator will change its precedence in the next major version, add explicit parentheses to avoid behavior change in "index" at line 1."#,
            r#"A non-numeric value encountered"#,
        ],
    },
    Case {
        template: r#"{{ [1]|shout }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($value) must be of type string, array given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ null|shout }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($value) must be of type string, null given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ date()|shout }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($value) must be of type string, DateTime given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{% set m %}<b>{% endset %}{{ m|shout }}|{{ two(m, 1) }}"#,
        data: Data::Empty,
        expected: Ok(r#"&lt;B&gt;!|&lt;b&gt;1"#),
        deprecations: &[],
    },
    Case {
        template: r#"{{ str(x) }}"#,
        data: Data::Nan,
        expected: Ok(r#"NAN"#),
        deprecations: &[r#"unexpected NAN value was coerced to string"#],
    },
    Case {
        template: r#"{{ int('3')|json_encode }}|{{ int(' 3')|json_encode }}|{{ int('3 ')|json_encode }}|{{ int('1e3')|json_encode }}|{{ int(true)|json_encode }}|{{ int(false)|json_encode }}|{{ int(5.0)|json_encode }}"#,
        data: Data::Empty,
        expected: Ok(r#"3|3|3|1000|1|0|5"#),
        deprecations: &[],
    },
    Case {
        template: r#"{{ int(2.5)|json_encode }}|{{ int('3.5')|json_encode }}|{{ int(' 1.5 ')|json_encode }}"#,
        data: Data::Empty,
        expected: Ok(r#"2|3|1"#),
        deprecations: &[
            r#"Implicit conversion from float 2.5 to int loses precision"#,
            r#"Implicit conversion from float-string "3.5" to int loses precision"#,
            r#"Implicit conversion from float-string " 1.5 " to int loses precision"#,
        ],
    },
    Case {
        template: r#"{{ int('abc') }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($n) must be of type int, string given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ int('1abc') }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($n) must be of type int, string given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ int('') }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($n) must be of type int, string given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ int('0x1A') }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($n) must be of type int, string given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ int(null) }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($n) must be of type int, null given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ int(1e20) }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($n) must be of type int, float given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ int('9999999999999999999') }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($n) must be of type int, string given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ int(x) }}"#,
        data: Data::Nan,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($n) must be of type int, float given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ int(x) }}"#,
        data: Data::Inf,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($n) must be of type int, float given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ int([]) }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($n) must be of type int, array given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ int(date()) }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($n) must be of type int, DateTime given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ float(1)|json_encode }}|{{ float('1e3')|json_encode }}|{{ float(true)|json_encode }}|{{ float(' 1.5')|json_encode }}|{{ float('7')|json_encode }}"#,
        data: Data::Empty,
        expected: Ok(r#"1|1000|1|1.5|7"#),
        deprecations: &[],
    },
    Case {
        template: r#"{{ float('x') }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($n) must be of type float, string given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ float(null) }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($n) must be of type float, null given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ bool(0)|json_encode }}|{{ bool('')|json_encode }}|{{ bool('0')|json_encode }}|{{ bool('0.0')|json_encode }}|{{ bool(2.5)|json_encode }}|{{ bool('a')|json_encode }}|{{ bool(0.0)|json_encode }}"#,
        data: Data::Empty,
        expected: Ok(r#"false|false|false|true|true|true|false"#),
        deprecations: &[],
    },
    Case {
        template: r#"{{ bool(x)|json_encode }}"#,
        data: Data::Nan,
        expected: Ok(r#"true"#),
        deprecations: &[r#"unexpected NAN value was coerced to bool"#],
    },
    Case {
        template: r#"{{ bool([]) }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($n) must be of type bool, array given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ bool(null) }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($n) must be of type bool, null given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ nint(null)|json_encode }}|{{ nint('5')|json_encode }}|{{ nint(5.0)|json_encode }}|{{ nstr(null)|json_encode }}|{{ nstr(5)|json_encode }}"#,
        data: Data::Empty,
        expected: Ok(r#"null|5|5|null|&quot;5&quot;"#),
        deprecations: &[],
    },
    Case {
        template: r#"{{ nint('x') }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($n) must be of type ?int, string given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ nstr([]) }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($n) must be of type ?string, array given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ nint() }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\SyntaxError"#,
            r#"Value for argument "n" is required for function "nint" in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ arr({a: 1, b: 2}) }}|{{ arr([]) }}|{{ values({a: 'x', b: 'y'})|join(',') }}"#,
        data: Data::Empty,
        expected: Ok(r#"2|0|x,y"#),
        deprecations: &[],
    },
    Case {
        template: r#"{{ arr('x') }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($n) must be of type array, string given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ values(null) }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($n) must be of type array, null given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ 'ab'|rep }}|{{ 'ab'|rep(3) }}|{{ 'ab'|rep(sep: '-', times: 2) }}|{{ 'ab'|rep(times: '2') }}|{{ 'ab'|rep(...{sep: '+'}) }}"#,
        data: Data::Empty,
        expected: Ok(r#"abab|ababab|ab-ab|abab|ab+ab"#),
        deprecations: &[],
    },
    Case {
        template: r#"{{ 'x'|rep(foo: 2) }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\SyntaxError"#,
            r#"Unknown argument "foo" for filter "rep(times, sep)" in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ 'x'|rep(...{times: 'a'}) }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #2 ($times) must be of type int, string given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ 'x'|rep(...{nope: 1}) }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("Unknown named parameter $nope") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ 'x'|rep('abc') }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #2 ($times) must be of type int, string given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ two('a') }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\SyntaxError"#,
            r#"Value for argument "b" is required for function "two" in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ two(b: 1, a: 2) }}"#,
        data: Data::Empty,
        expected: Ok(r#"21"#),
        deprecations: &[],
    },
    Case {
        template: r#"{{ flo()|json_encode }}|{{ flo(2)|json_encode }}"#,
        data: Data::Empty,
        expected: Ok(r#"1|2"#),
        deprecations: &[],
    },
    Case {
        template: r#"{{ 'a'|ctx }}|{{ []|ctx }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #2 ($value) must be of type string, array given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ []|dyn_foo }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #2 ($value) must be of type string, array given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ 'x'|dyn_foo }}"#,
        data: Data::Empty,
        expected: Ok(r#"foox"#),
        deprecations: &[],
    },
    Case {
        template: r#"{{ 4 is even_int ? 'y' : 'n' }}{{ '5' is even_int ? 'y' : 'n' }}{{ 6.0 is even_int ? 'y' : 'n' }}"#,
        data: Data::Empty,
        expected: Ok(r#"yny"#),
        deprecations: &[],
    },
    Case {
        template: r#"{{ 'x' is even_int ? 'y' : 'n' }}"#,
        data: Data::Empty,
        expected: Err((
            r#"Twig\Error\RuntimeError"#,
            r#"An exception has been thrown during the rendering of a template ("{closure}(): Argument #1 ($value) must be of type int, string given") in "index" at line 1."#,
        )),
        deprecations: &[],
    },
    Case {
        template: r#"{{ 2.5 is even_int ? 'y' : 'n' }}"#,
        data: Data::Empty,
        expected: Ok(r#"y"#),
        deprecations: &[r#"Implicit conversion from float 2.5 to int loses precision"#],
    },
];
