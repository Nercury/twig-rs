//! Per-render globals (`TemplateWrapper::with_globals`): the globals of one render, set over the environment's, reach
//! everything the environment's globals reach (the page, includes, embeds, parents and blocks, macros of any
//! template, arrow functions, `with`, the block methods), while the context still wins over them.

use std::sync::Arc;
use std::thread;

use twig::extension::Call;
use twig::{Array, ArrayLoader, Environment, TwigFunction, Value, context};

fn env(templates: &[(&str, &str)]) -> Environment {
    Environment::new(ArrayLoader::new(templates.iter().copied()))
}

fn render(env: &Environment, name: &str, globals: Array, context: Array) -> String {
    env.load(name)
        .unwrap()
        .with_globals(globals)
        .render(context)
        .unwrap()
}

#[test]
fn page_include_and_embed_see_them() {
    let env = env(&[
        (
            "page",
            "{{ token }}|{{ include('part') }}|{% include 'part' only %}|{% embed 'box' %}{% block body %}{{ token }}{% endblock %}{% endembed %}",
        ),
        ("part", "[{{ token }}]"),
        ("box", "<{% block body %}{% endblock %}>"),
    ]);
    let globals = context! { token => "t1" };
    assert_eq!(
        render(&env, "page", globals, Array::new()),
        "t1|[t1]|[t1]|<t1>"
    );
}

#[test]
fn parents_and_blocks_see_them() {
    let env = env(&[
        (
            "child",
            "{% extends 'layout' %}{% block title %}{{ parent() }}/{{ user }}{% endblock %}",
        ),
        (
            "layout",
            "{% block title %}{{ site }}{% endblock %}:{% block body %}{{ user }}{% endblock %}",
        ),
    ]);
    let globals = context! { site => "S", user => "Ana" };
    assert_eq!(render(&env, "child", globals, Array::new()), "S/Ana:Ana");
}

#[test]
fn dynamic_parents_and_block_methods_see_them() {
    let env = env(&[
        (
            "child",
            "{% extends layout %}{% block title %}{{ user }}{% endblock %}",
        ),
        ("a", "A:{% block title %}{% endblock %}"),
        (
            "b",
            "B:{% block title %}{% endblock %}{% block extra %}{% endblock %}",
        ),
    ]);
    let child = env
        .load("child")
        .unwrap()
        .with_globals(context! { layout => "b", user => "Ana" });
    assert_eq!(child.render(Array::new()).unwrap(), "B:Ana");
    assert_eq!(child.render_block("title", Array::new()).unwrap(), "Ana");
    assert!(child.has_block("extra", Array::new()).unwrap());
    assert_eq!(child.block_names(Array::new()).unwrap(), ["title", "extra"]);
    // the context wins over the render's globals
    assert_eq!(child.render(context! { layout => "a" }).unwrap(), "A:Ana");
    let mut out = Vec::new();
    child
        .display_block("title", Array::new(), &mut out)
        .unwrap();
    assert_eq!(out, b"Ana");
}

#[test]
fn macros_see_them_from_any_template() {
    let env = env(&[
        (
            "page",
            "{% import 'forms' as forms %}{% from 'forms' import csrf %}{{ forms.csrf() }}{{ csrf() }}{{ _self.local() }}\
             {% macro local() %}<{{ token }}>{% endmacro %}",
        ),
        (
            "forms",
            "{% macro csrf() %}[{{ token }}{{ _self.nested() }}]{% endmacro %}{% macro nested() %}({{ token }}){% endmacro %}",
        ),
    ]);
    let globals = context! { token => "t1" };
    // the page's context does not reach the macros; the render's globals do
    assert_eq!(
        render(&env, "page", globals, context! { other => 1 }),
        "[t1(t1)][t1(t1)]<t1>"
    );
}

#[test]
fn macro_arguments_and_context_win_over_them() {
    let env = env(&[
        (
            "page",
            "{% import _self as m %}{{ token }} {{ m.show() }} {{ m.show('arg') }}\
             {% macro show(token = null) %}{{ token ?? 'none' }}{% endmacro %}",
        ),
        ("plain", "{{ token }}"),
    ]);
    let globals = context! { token => "global" };
    // a macro parameter is in the macro's context, even when it takes its default
    assert_eq!(
        render(&env, "page", globals.clone(), context! { token => "ctx" }),
        "ctx none arg"
    );
    assert_eq!(render(&env, "plain", globals, Array::new()), "global");
}

#[test]
fn arrow_functions_and_with_see_them() {
    let env = env(&[(
        "page",
        "{% import _self as m %}{{ [1, 2]|map(x => x ~ token)|join(',') }}|\
         {% with {a: 1} only %}{{ a }}{{ token }}{% endwith %}|{{ m.arrow() }}\
         {% macro arrow() %}{{ [3]|map(x => x ~ token)|join }}{% endmacro %}",
    )]);
    assert_eq!(
        render(&env, "page", context! { token => "t" }, Array::new()),
        "1t,2t|1t|3t"
    );
}

#[test]
fn they_override_the_environment_globals_in_place() {
    let env = env(&[
        (
            "keys",
            "{{ _context|keys|join(',') }}={{ a }}{{ b }}{{ c }}",
        ),
        ("plain", "{{ a }}{{ b }}"),
    ]);
    env.add_global("a", "1").unwrap();
    env.add_global("b", "2").unwrap();
    // `b` keeps its place and takes the render's value, `c` comes last; the context comes first
    assert_eq!(
        render(
            &env,
            "keys",
            context! { c => "C", b => "B" },
            context! { x => "" }
        ),
        "x,a,b,c=1BC"
    );
    // the environment is unchanged
    assert_eq!(env.globals(), context! { a => "1", b => "2" });
    assert_eq!(env.render("plain", Array::new()).unwrap(), "12");
}

#[test]
fn callables_with_needs_context_find_them_inside_macros() {
    let env = env(&[(
        "page",
        "{% import _self as m %}{{ m.form() }}{% macro form() %}{{ csrf_token() }}{% endmacro %}",
    )]);
    env.add_function(
        TwigFunction::typed("csrf_token", |call: &mut Call<'_>| {
            match call.context().get_str(b"session") {
                Some(Value::String(session)) => format!("token-{}", session.to_string_lossy()),
                _ => "no session".to_owned(),
            }
        })
        .needs_context(),
    )
    .unwrap();
    assert_eq!(
        render(&env, "page", context! { session => "s1" }, Array::new()),
        "token-s1"
    );
    assert_eq!(env.render("page", Array::new()).unwrap(), "no session");
}

#[test]
fn renders_started_by_rust_callables_have_their_own_globals() {
    let env = env(&[
        ("page", "{{ token }} {{ nested() }} {{ tpl.render() }}"),
        ("inner", "{{ token }}"),
    ]);
    env.add_global("token", "env").unwrap();
    env.add_function(
        TwigFunction::typed("nested", |call: &mut Call<'_>| {
            call.env().render("inner", Array::new())
        })
        .needs_environment(),
    )
    .unwrap();
    let inner = env.load("inner").unwrap();
    // a nested render started from Rust has the environment's globals; a wrapper called by the template belongs to
    // the render
    assert_eq!(
        render(
            &env,
            "page",
            context! { token => "req" },
            context! { tpl => inner.to_value() }
        ),
        "req env req"
    );
}

#[test]
fn environment_global_changes_during_the_render_are_seen() {
    let env = env(&[
        (
            "page",
            "{{ include('part') }}{{ change() }}{{ include('part') }}{% include 'part' only %}",
        ),
        ("part", "[{{ site }}{{ token }}]"),
    ]);
    env.add_global("site", "a").unwrap();
    env.add_function(
        TwigFunction::typed("change", |call: &mut Call<'_>| {
            call.env().add_global("site", "b").map(|()| "")
        })
        .needs_environment(),
    )
    .unwrap();
    // the page's context holds `site` from the start; a template rendered without it gets the new value
    assert_eq!(
        render(&env, "page", context! { token => "t" }, Array::new()),
        "[at][at][bt]"
    );
}

#[test]
fn every_entry_point_keeps_them() {
    let env = env(&[("page", "{{ token }}")]);
    let page = env
        .load("page")
        .unwrap()
        .with_globals(context! { token => "t" });
    assert_eq!(env.render(&page, Array::new()).unwrap(), "t");
    assert_eq!(env.render_bytes(&page, Array::new()).unwrap(), b"t");
    let mut out = Vec::new();
    env.display(&page, Array::new(), &mut out).unwrap();
    page.stream(Array::new(), &mut out).unwrap();
    assert_eq!(out, b"tt");
    // given again, they replace those given before
    let page = page.with_globals(context! { other => 1 });
    assert_eq!(page.render(Array::new()).unwrap(), "");
}

#[test]
fn concurrent_renders_keep_their_own() {
    let env = Arc::new(env(&[
        (
            "page",
            "{% import 'forms' as forms %}{{ user }}:{{ forms.token() }}:{{ include('part') }}",
        ),
        ("forms", "{% macro token() %}{{ user }}{% endmacro %}"),
        ("part", "{{ user }}"),
    ]));
    env.add_global("user", "nobody").unwrap();
    let threads: Vec<_> = (0..8)
        .map(|i| {
            let env = Arc::clone(&env);
            thread::spawn(move || {
                let page = env.load("page").unwrap();
                for round in 0..200 {
                    let user = format!("u{i}-{round}");
                    let html = page
                        .clone()
                        .with_globals(context! { user => user.as_str() })
                        .render(Array::new())
                        .unwrap();
                    assert_eq!(html, format!("{user}:{user}:{user}"));
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!(
        env.render("page", Array::new()).unwrap(),
        "nobody:nobody:nobody"
    );
}

#[test]
fn they_render_like_the_same_globals_added_to_the_environment() {
    let templates: &[(&str, &str)] = &[
        (
            "page",
            "{% extends 'layout' %}{% import 'forms' as forms %}{% block body %}{{ parent() }}{{ forms.row(1) }}\
             {{ include('part', {x: 2}, with_context = false) }}{{ _context|keys|join(',') }}{% endblock %}",
        ),
        (
            "layout",
            "<{% block body %}{{ a }}{{ b ?? '-' }}{% endblock %}>{{ c is defined ? c : 'no c' }}",
        ),
        (
            "forms",
            "{% macro row(v) %}{{ v }}{{ a }}{{ b ?? '-' }}{{ _context|keys|join(',') }}{% endmacro %}",
        ),
        (
            "part",
            "{{ x }}{{ a }}{{ c ?? '' }}{{ _context|keys|join(',') }}",
        ),
    ];
    let globals = context! { b => "B", c => "C", a => "A2" };
    let context = context! { c => "ctx" };
    let with_overlay = env(templates);
    with_overlay.add_global("a", "A").unwrap();
    let added = env(templates);
    added.add_global("a", "A").unwrap();
    for (key, value) in globals.iter() {
        added.add_global(&key.to_string(), value.clone()).unwrap();
    }
    let expected = added.render("page", context.clone()).unwrap();
    assert_eq!(render(&with_overlay, "page", globals, context), expected);
    assert_eq!(expected, "<A2B1A2Bv,varargs,a,b,c2A2Cx,a,b,cc,a,b>ctx");
}
