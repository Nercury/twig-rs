//! Stack safety of the runtime around the VM: the sandbox's string checks, the iterators of `filter`, `__toString()`
//! chains, renders nested through the host, lookups up the parents, and the drops of shared arrays, template
//! lineages, block chains, chained loaders and error chains. Every case runs on a thread of 1 MiB (the stack of the
//! Windows main thread), where each of them overflowed the stack or hung before. Expected outputs and errors are PHP
//! Twig 3.31.1's on PHP 8.5.13 (oracle), or the documented twig-rs limits (`reference/deviations.md`: "Recursion
//! depth", "Stack limits").

use std::sync::Arc;

use twig::escaper::DefaultStrategy;
use twig::extension::runtime::CallableRuntime;
use twig::extension::{CallableParameter, FunctionOptions, PhpCallable, TwigFunction};
use twig::loader::{ArrayLoader, ChainLoader, Loader};
use twig::runtime::{BlockChain, Sandbox, SandboxExtension, SecurityPolicy};
use twig::value::object::{ArrayObject, FetchMode, MAX_TO_STRING_DEPTH, ObjectBuilder};
use twig::value::{Array, PhpError, Value};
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

fn options(max_depth: usize) -> EnvironmentOptions {
    EnvironmentOptions {
        autoescape: DefaultStrategy::Disabled,
        max_depth,
        ..Default::default()
    }
}

fn env(templates: Vec<(&'static str, String)>) -> Environment {
    Environment::with_options(ArrayLoader::new(templates), options(200))
}

/// An environment with the sandbox extension registered but not sandboxing (Twig's integration tests): every
/// printed, concatenated or spread value is walked for objects whose `__toString()` the policy would have to allow.
fn env_with_sandbox_extension(code: String) -> Environment {
    let env = env(vec![("index", code)]);
    env.add_extension(Arc::new(SandboxExtension::new(
        Arc::new(SecurityPolicy::new()),
        false,
    )))
    .unwrap();
    env
}

/// A strict sandbox allowing `tags` and `filters` only.
fn strict_sandbox(code: String, tags: &[&str], filters: &[&str], autoescape: bool) -> Sandbox {
    let mut options = options(200);
    if autoescape {
        options.autoescape = DefaultStrategy::html();
    }
    let env = Environment::with_options(ArrayLoader::new([("index", code)]), options);
    let policy = SecurityPolicy::new();
    policy.set_allowed_tags(tags.iter().copied());
    policy.set_allowed_filters(filters.iter().copied());
    policy.set_strict(true);
    Sandbox::new(env, Arc::new(policy)).unwrap()
}

/// `{% set name = [] %}{% for i in 1..n %}{% set name = [name] %}{% endfor %}`: an array nested `n + 1` deep.
fn build(name: &str, n: usize) -> String {
    format!(
        "{{% set {name} = [] %}}{{% for i in 1..{n} %}}{{% set {name} = [{name}] %}}{{% endfor %}}"
    )
}

/// An array nested `n + 1` deep, built by the host.
fn nested_array(n: usize) -> Value {
    let mut value = Value::Array(Array::new());
    for _ in 0..n {
        value = Value::Array(Array::from_values([value]));
    }
    value
}

fn context(name: &str, value: Value) -> Array {
    let mut context = Array::new();
    context.insert(name, value);
    context
}

fn wrapped(message: &str) -> String {
    format!(
        "An exception has been thrown during the rendering of a template (\"{message}\") in \"index\" at line 1."
    )
}

const DEPTH_ERROR: &str = "Maximum template call depth of 200 reached (twig-rs limit).";

#[test]
fn the_sandbox_walks_deep_arrays_built_by_templates() {
    on_small_stack(|| {
        // SecurityChecker::ensureToStringAllowed() walks arrays whether the template is sandboxed or not
        let a = build("a", 5000);
        let render = |code: String| env_with_sandbox_extension(code).render("index", Array::new());
        assert_eq!(render(format!("{a}[{{{{ a }}}}]")).unwrap(), "[Array]");
        assert_eq!(render(format!("{a}{{{{ a ~ '' }}}}")).unwrap(), "Array");
        // ensureSpreadAllowed()
        assert_eq!(render(format!("{a}{{{{ [...a]|length }}}}")).unwrap(), "1");
        assert_eq!(
            render("[{{ range(1, 5000)|reduce((c, v) => [c], []) }}]".to_owned()).unwrap(),
            "[Array]"
        );
        // a global strict sandbox and a single print, the array written as a literal (PHP prints "Array" for 3,000
        // and 9,000 levels; compiling deep literals takes time quadratic in their depth)
        let literal = format!("{}1{}", "[".repeat(1700), "]".repeat(1700));
        let sandbox = strict_sandbox(
            format!("{{{{ {{y: {literal}}}.y }}}}"),
            &[],
            &["escape"],
            true,
        );
        assert_eq!(sandbox.render("index", Array::new()).unwrap(), "Array");
        // the contexts of nested loops nest through `_parent` (PHP compiles at most 997 nested `for` tags)
        let fors = format!(
            "{}{{{{ _parent }}}}{}",
            "{% for i in [1] %}".repeat(2000),
            "{% endfor %}".repeat(2000)
        );
        let sandbox = strict_sandbox(fors, &["for"], &[], false);
        assert_eq!(sandbox.render("index", Array::new()).unwrap(), "Array");
    });
}

#[test]
fn the_sandbox_walks_deep_host_data() {
    on_small_stack(|| {
        let sandbox = strict_sandbox("{{ a }}".to_owned(), &[], &[], false);
        assert_eq!(
            sandbox
                .render("index", context("a", nested_array(5000)))
                .unwrap(),
            "Array"
        );
        // ArrayObjects (IteratorAggregate) nested 5,000 deep
        let mut object =
            Value::Object(ArrayObject::new(Array::from_values([Value::Int(1)])).into_ref());
        for _ in 0..5000 {
            object = Value::Object(ArrayObject::new(Array::from_values([object])).into_ref());
        }
        let env = env_with_sandbox_extension("{{ a|length }}".to_owned());
        assert_eq!(
            env.render("index", context("a", object.clone())).unwrap(),
            "1"
        );
        let sandbox = strict_sandbox("{{ a|length }}".to_owned(), &[], &["length"], false);
        assert_eq!(sandbox.render("index", context("a", object)).unwrap(), "1");
        // IteratorAggregates nested 10,000 deep, each searched once
        let mut aggregate = Value::Int(1);
        for _ in 0..10_000 {
            let inner = aggregate.clone();
            aggregate = ObjectBuilder::new("Agg")
                .iterable(move |_, _| Ok(Array::from_values([inner.clone()])))
                .build()
                .into();
        }
        assert_eq!(
            sandbox
                .render("index", context("a", aggregate.clone()))
                .unwrap(),
            "1"
        );
        let sandbox = strict_sandbox("{{ a }}".to_owned(), &[], &[], false);
        assert_eq!(
            sandbox
                .render("index", context("a", aggregate))
                .unwrap_err()
                .to_string(),
            wrapped("Object of class Agg could not be converted to string")
        );
    });
}

#[test]
fn chains_of_filter_iterators() {
    on_small_stack(|| {
        // two SPL iterators per `filter` (PHP renders "123" at 5,000 levels and crashes at 20,000)
        let ao = Value::Object(
            ArrayObject::new(Array::from_values([
                Value::Int(1),
                Value::Int(2),
                Value::Int(3),
            ]))
            .into_ref(),
        );
        let code = "{% set c = ao %}{% for i in 1..1000 %}{% set c = c|filter(v => true) %}{% endfor %}{% for v in c %}{{ v }}{% endfor %}|{{ c|length }}|{{ c|first }}|{{ c|join(',') }}|{{ c is empty ? 'Y' : 'N' }}";
        let env = env(vec![("index", code.to_owned())]);
        assert_eq!(
            env.render("index", context("ao", ao)).unwrap(),
            "123|3|1|1,2,3|N"
        );
    });
}

/// `n` host objects whose `__toString()` returns the next one (PHP's coercive `string` return type converts it),
/// around `"leaf"`.
fn to_string_chain(n: usize) -> Value {
    let mut object = Value::from("leaf");
    for _ in 0..n {
        object = ObjectBuilder::new("Wrap")
            .property("inner", object)
            .stringable(|this, diag| this.read_property(b"inner", FetchMode::Read, diag))
            .build()
            .into();
    }
    object
}

#[test]
fn chains_of_to_string_up_to_where_php_stops() {
    on_small_stack(|| {
        let env = env(vec![("index", "{{ o }}".to_owned())]);
        let render = |n: usize| env.render("index", context("o", to_string_chain(n)));
        assert_eq!(render(3000).unwrap(), "leaf");
        assert_eq!(render(MAX_TO_STRING_DEPTH).unwrap(), "leaf");
        // the next call hits PHP's stack limit, which each call below it turns into a TypeError
        let error = render(MAX_TO_STRING_DEPTH + 1).unwrap_err();
        assert_eq!(
            error.to_string(),
            wrapped("Wrap::__toString(): Return value must be of type string, Wrap returned")
        );
        let previous = error.previous().unwrap();
        let mut php = previous
            .downcast_ref::<twig::Error>()
            .and_then(twig::Error::php_error)
            .or_else(|| previous.downcast_ref::<PhpError>())
            .unwrap();
        let mut type_errors = 0;
        while let Some(previous) = php.previous() {
            type_errors += 1;
            php = previous;
        }
        assert_eq!(type_errors, MAX_TO_STRING_DEPTH);
        assert_eq!(
            php.message_lossy(),
            "Maximum call stack size of 8339456 bytes (zend.max_allowed_stack_size - zend.reserved_stack_size) reached. Infinite recursion?"
        );
        // the conversions below are counted down again
        assert_eq!(render(10).unwrap(), "leaf");
        assert!(render(100_000).is_err());
    });
}

/// An environment whose function `rerender(n)` renders `index` again with `n` (Twig: `$env->render()` called by a
/// function of an extension).
fn env_rendering_itself(code: &str) -> Environment {
    let env = env(vec![("index", code.to_owned())]);
    let rerender = PhpCallable::closure(vec![CallableParameter::required("n")]);
    CallableRuntime::new(|call| {
        let n = call.arg(0).cloned().unwrap_or_default();
        let output = call.env().render("index", context("n", n))?;
        Ok(Value::from(output))
    })
    .attach(&rerender);
    env.add_function(TwigFunction::new(
        "rerender",
        Some(rerender),
        FunctionOptions::default(),
    ))
    .unwrap();
    env
}

#[test]
fn renders_nested_through_the_host_count_toward_max_depth() {
    on_small_stack(|| {
        let nested =
            env_rendering_itself("{% if n > 0 %}{{ rerender(n - 1) }}{% else %}bottom{% endif %}");
        let render = |n: i64| nested.render("index", context("n", Value::Int(n)));
        assert_eq!(render(50).unwrap(), "bottom");
        let error = render(5000).unwrap_err();
        assert!(error.to_string().contains(DEPTH_ERROR), "{error}");
        // the depth is back at 0 for the next render
        assert_eq!(render(50).unwrap(), "bottom");
        // PHP recurses until its stack limit
        let forever = env_rendering_itself("{{ rerender(0) }}");
        let error = forever.render("index", Array::new()).unwrap_err();
        assert!(error.to_string().contains(DEPTH_ERROR), "{error}");
        // two environments rendering each other's templates through their wrappers
        let code = "{% if n > 0 %}{{ other.render({n: n - 1, me: other, other: me}) }}{% else %}.{% endif %}";
        let a = env(vec![("index", code.to_owned())]);
        let b = env(vec![("index", code.to_owned())]);
        let mut ctx = context("n", Value::Int(5000));
        ctx.insert("me", a.load("index").unwrap().to_value());
        ctx.insert("other", b.load("index").unwrap().to_value());
        let error = a.render("index", ctx).unwrap_err();
        assert!(error.to_string().contains(DEPTH_ERROR), "{error}");
    });
}

#[test]
fn macro_lookups_up_a_cycle_of_parents_stop_at_max_depth() {
    on_small_stack(|| {
        // PHP loops forever (MacroNamespace::resolve() and findDeclaredName() walk up the parents in `while (true)`)
        let cycle = |index: &str| {
            env(vec![
                ("index", index.to_owned()),
                ("a", "{% extends 'b' %}".to_owned()),
                ("b", "{% extends 'a' %}".to_owned()),
            ])
            .render("index", Array::new())
            .map_err(|e| e.to_string())
        };
        assert_eq!(
            cycle("{% import 'a' as m %}{{ m.nope() }}"),
            Err(wrapped(DEPTH_ERROR))
        );
        assert_eq!(
            cycle("{% import 'a' as m %}{{ m.nope is defined ? 'y' : 'n' }}"),
            Err(wrapped(DEPTH_ERROR))
        );
        let own = env(vec![(
            "index",
            "{% extends _self %}{% import _self as m %}{% set x = m.nope() %}".to_owned(),
        )]);
        assert_eq!(
            own.render("index", Array::new()).unwrap_err().to_string(),
            wrapped(DEPTH_ERROR)
        );
        // a lineage within the limit is searched to its end
        let chain = env(vec![
            (
                "index",
                "{% import 'c' as m %}{{ m.hello() }}|{{ m.nope is defined ? 'y' : 'n' }}"
                    .to_owned(),
            ),
            ("c", "{% extends 'd' %}".to_owned()),
            ("d", "{% macro hello() %}hi{% endmacro %}".to_owned()),
        ]);
        assert_eq!(chain.render("index", Array::new()).unwrap(), "hi|n");
    });
}

/// Templates `t0` (a block) and `t1`..`tn`, each extending the one before it.
fn lineage(n: usize) -> Environment {
    let mut templates = vec![("t0".to_owned(), "{% block b %}0{% endblock %}".to_owned())];
    for i in 1..=n {
        templates.push((format!("t{i}"), format!("{{% extends 't{}' %}}", i - 1)));
    }
    Environment::with_options(ArrayLoader::new(templates), options(200))
}

#[test]
fn long_lineages_drop() {
    on_small_stack(|| {
        // the block chain resolves the whole lineage (Twig's BlockChain has no depth limit); the host keeps the last
        // template, which then holds the only handle of its parent, and so on
        let n = 5000;
        let env = lineage(n);
        let last = env.load(format!("t{n}").as_str()).unwrap();
        let chain = BlockChain::new(&env, [last.clone()], Array::new()).unwrap();
        assert_eq!(chain.render_block("b", Array::new()).unwrap(), "0");
        drop(chain);
        drop(env);
        drop(last);
        // renders failing at max_depth resolve 200 parents each; the environment then drops its cache in any order
        let env = lineage(n);
        for i in (0..=n).rev().step_by(150) {
            let result = env.render(format!("t{i}").as_str(), Array::new());
            if i > 1000 {
                assert!(result.unwrap_err().to_string().contains(DEPTH_ERROR));
            }
        }
        drop(env);
    });
}

#[test]
fn nested_block_chains_drop() {
    on_small_stack(|| {
        let env = env(vec![("index", "{% block b %}x{% endblock %}".to_owned())]);
        let mut chain = BlockChain::new(&env, ["index"], Array::new()).unwrap();
        for _ in 0..10_000 {
            chain = BlockChain::new(&env, [chain], Array::new()).unwrap();
        }
        assert_eq!(chain.render_block("b", Array::new()).unwrap(), "x");
        drop(chain);
    });
}

#[test]
fn nested_chain_loaders() {
    on_small_stack(|| {
        let nest = |n: usize| {
            let mut loader: Arc<dyn Loader> = Arc::new(ArrayLoader::new([("index", "x")]));
            for _ in 0..n {
                loader = Arc::new(ChainLoader::new([loader]));
            }
            loader
        };
        let env = Environment::with_shared_loader(nest(5000), options(200));
        assert_eq!(env.render("index", Array::new()).unwrap(), "x");
        assert!(env.render("missing", Array::new()).is_err());
        drop(env);
        drop(nest(50_000));
    });
}

#[test]
fn long_chains_of_previous_errors() {
    on_small_stack(|| {
        let mut error = twig::Error::runtime("leaf");
        for i in 0..100_000 {
            error = twig::Error::runtime(format!("level {i}")).with_previous(error);
        }
        assert_eq!(error.to_string(), "level 99999");
        drop(error.clone());
        drop(error);
        let mut error = twig::Error::runtime("leaf");
        for i in 0..5000 {
            error = twig::Error::runtime(format!("level {i}")).with_previous(error);
        }
        assert!(format!("{error:#?}").contains("\"leaf\""));
        assert!(format!("{error:?}").ends_with("\ncaused by: Twig\\Error\\RuntimeError: leaf"));
        let mut php = PhpError::error("leaf");
        for i in 0..100_000 {
            php = PhpError::error(format!("level {i}")).with_previous(php);
        }
        let copy = php.clone();
        drop(php);
        let mut depth = 0;
        let mut e = &copy;
        while let Some(previous) = e.previous() {
            depth += 1;
            e = previous;
        }
        assert_eq!(
            (depth, e.message_lossy().into_owned()),
            (100_000, "leaf".to_owned())
        );
        let error = twig::Error::php(copy);
        assert!(format!("{error:#?}").ends_with("}"));
        assert!(format!("{error:?}").ends_with("\ncaused by: Error: leaf"));
        drop(error);
    });
}

#[test]
fn nested_embeds() {
    on_small_stack(|| {
        // PHP renders "x"; each embed is a nested unit
        let n = 1000;
        let code = format!(
            "{}x{}",
            "{% embed 'e' %}{% block b %}".repeat(n),
            "{% endblock %}{% endembed %}".repeat(n)
        );
        let templates = vec![
            ("index", code),
            ("e", "{% block b %}{% endblock %}".to_owned()),
        ];
        let env = Environment::with_options(ArrayLoader::new(templates), options(10_000));
        assert_eq!(env.render("index", Array::new()).unwrap(), "x");
    });
}

#[test]
fn arrays_sharing_their_tables_drop() {
    on_small_stack(|| {
        // 5,000 levels, each holding the level below twice (PHP renders "done" at 100,000 levels)
        let env = env(vec![(
            "index",
            "{% set a = [] %}{% for i in 1..5000 %}{% set a = [a, a] %}{% endfor %}done|{{ (range(1, 5000)|reduce((c, v) => [c, c], []))|length }}".to_owned(),
        )]);
        assert_eq!(env.render("index", Array::new()).unwrap(), "done|2");
        let mut value = Value::Array(Array::new());
        for _ in 0..100_000 {
            value = Value::Array(Array::from_values([value.clone(), value]));
        }
        drop(value);
    });
}
