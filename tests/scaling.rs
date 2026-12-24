//! Time and memory that grow with the size of a template the way they grow in PHP Twig: inputs far larger than where a
//! cost quadratic in their size (or worse) would show, each compiled and rendered within a generous deadline. They
//! took from tens of seconds to hours, or gigabytes of memory, when the syntax tree's containers searched every child
//! on each append, the code generator copied the arguments of calls and folded the operands of every level of a tree
//! again, the parser copied its state for each nested discarded part, the comparisons searched their recursion guards
//! and a chain of `~` copied the string made so far at each level; PHP takes linear time for all of them
//! (`research/size.md`).
//!
//! A deadline missed fails the test without waiting for the work to end.

use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use twig::escaper::DefaultStrategy;
use twig::extension::DebugExtension;
use twig::loader::ArrayLoader;
use twig::value::Array;
use twig::{Environment, EnvironmentOptions};

#[path = "common/stack.rs"]
mod small_stack;

/// How long a case may take, even in a debug build on a loaded machine; the costs these tests guard against take
/// far longer at their sizes.
const DEADLINE: Duration = Duration::from_secs(30);

/// Renders `index` of `templates` on a thread of its own: the output, or the error message.
fn render_within(what: &str, templates: Vec<(&'static str, String)>) -> Result<String, String> {
    let (send, receive) = mpsc::channel();
    let size = small_stack::size_for(8 << 20);
    std::thread::Builder::new()
        .stack_size(size)
        .spawn(move || {
            twig::value::stack::with_stack_size(size - (1 << 16), move || {
                let env = Environment::with_options(
                    ArrayLoader::new(templates),
                    EnvironmentOptions {
                        autoescape: DefaultStrategy::Disabled,
                        debug: true,
                        ..Default::default()
                    },
                );
                env.add_extension(Arc::new(DebugExtension::new())).unwrap();
                let _ = send.send(env.render("index", Array::new()).map_err(|e| e.to_string()));
            });
        })
        .unwrap();
    let start = Instant::now();
    match receive.recv_timeout(DEADLINE) {
        Ok(result) => {
            eprintln!("{what}: {:.2?}", start.elapsed());
            result
        }
        Err(_) => panic!("{what} took longer than {DEADLINE:?}"),
    }
}

fn render(what: &str, code: String) -> Result<String, String> {
    render_within(what, vec![("index", code)])
}

/// Long lists of siblings: prints, blocks, macros, `elseif` branches.
#[test]
fn siblings_compile_in_linear_time() {
    let n = 100_000;
    assert_eq!(render("prints", "{{ 'x' }}".repeat(n)).unwrap().len(), n);
    let n = 30_000;
    let blocks: String = (0..n)
        .map(|i| format!("{{% block b{i} %}}{}{{% endblock %}}", i % 10))
        .collect();
    assert_eq!(render("blocks", blocks).unwrap().len(), n);
    let n = 40_000;
    let macros: String = (0..n)
        .map(|i| format!("{{% macro m{i}() %}}{{% endmacro %}}"))
        .collect();
    assert_eq!(
        render("macros", macros + "{{ _self.m39999() }}.").unwrap(),
        "."
    );
    let n = 50_000;
    let branches = format!(
        "{{% set x = 2 %}}{{% if x == 0 %}}0{}{{% endif %}}",
        (1..n)
            .map(|i| format!("{{% elseif x == {i} %}}{i}"))
            .collect::<String>()
    );
    assert_eq!(render("elseif", branches).unwrap(), "2");
}

/// Deep trees within the nesting limit: chains of `~` (of constants, which the code generator folds, and at runtime), of
/// `and`, nested arrays and hashes, nested calls (of variadic callables too).
#[test]
fn deep_trees_compile_in_linear_time() {
    let n = 9_000;
    let chain = format!("{{{{ ({})|length }}}}", vec!["'ab'"; n].join(" ~ "));
    assert_eq!(
        render("constant ~ chain", chain).unwrap(),
        (2 * n).to_string()
    );
    // at runtime: a string of 8,893 bytes joined 9,000 times (copying the string made so far at each level would copy
    // some 360 GB)
    let chain = format!(
        "{{% set s = range(1, 2500)|join %}}{{{{ ({})|length }}}}",
        vec!["s"; n].join(" ~ ")
    );
    assert_eq!(
        render("runtime ~ chain", chain).unwrap(),
        (8_893 * n).to_string()
    );
    let chain = format!("{{{{ {} ? 1 : 0 }}}}", vec!["x"; n].join(" and "));
    assert_eq!(render("and chain", chain).unwrap(), "0");
    let arrays = format!("{{{{ {}1{}|length }}}}", "[".repeat(n), "]".repeat(n));
    assert_eq!(render("nested arrays", arrays).unwrap(), "1");
    let hashes = format!(
        "{{% include 'e' with {}1{} %}}",
        "{a: ".repeat(n),
        "}".repeat(n)
    );
    let templates = vec![("index", hashes), ("e", "e".to_owned())];
    assert_eq!(render_within("nested hashes", templates).unwrap(), "e");
    let n = 4_000;
    let calls = format!("{{{{ {}0{} }}}}", "random(".repeat(n), ")".repeat(n));
    assert_eq!(render("nested calls", calls).unwrap(), "0");
    let attributes = format!(
        "{{{{ {}x{} }}}}",
        "attribute(".repeat(n),
        ", 'a')".repeat(n)
    );
    assert_eq!(render("nested attribute()", attributes).unwrap(), "");
    // `dump` is variadic: the array of its arguments holds the nested call
    let dumps = format!("{{{{ {}1{} }}}}", "dump(".repeat(n), ")".repeat(n));
    // `string(<length>) "<inner>"\n` around `int(1)\n`
    let length = (1..n).fold(7, |inner, _| inner + 12 + inner.to_string().len());
    assert_eq!(render("nested dump()", dumps).unwrap().len(), length);
}

/// Nested `guard` tags whose callable does not exist discard what they parse, after a large macro and with a macro
/// in each of them.
#[test]
fn nested_discarded_parts_take_linear_time() {
    let d = 2_000;
    let guards = format!(
        "{{% macro m() %}}{}{{% endmacro %}}{}{}done",
        "{{ x }}".repeat(20_000),
        "{% guard function nope %}".repeat(d),
        "{% endguard %}".repeat(d)
    );
    assert_eq!(render("guards after a macro", guards).unwrap(), "done");
    let mut guards: String = (0..d)
        .map(|i| {
            format!("{{% guard function nope %}}{{% macro m{i}() %}}{{{{ x }}}}{{% endmacro %}}")
        })
        .collect();
    guards.push_str(&"{% endguard %}".repeat(d));
    assert_eq!(render("macros in guards", guards + "done").unwrap(), "done");
}

/// Loose comparisons of deep arrays, and many embedded templates.
#[test]
fn deep_comparisons_and_many_embeds_take_linear_time() {
    let n = 34_000;
    let compare = format!(
        "{{% set a = [] %}}{{% for i in 1..{n} %}}{{% set a = [a] %}}{{% endfor %}}{{% set b = [] %}}{{% for i in 1..{n} %}}{{% set b = [b] %}}{{% endfor %}}{{% for i in 1..20 %}}{{{{ a == b ? 1 : 0 }}}}{{% endfor %}}"
    );
    assert_eq!(render("deep comparisons", compare).unwrap(), "1".repeat(20));
    let n = 8_000;
    let templates = vec![
        (
            "index",
            "{% embed 'e' %}{% block c %}x{% endblock %}{% endembed %}".repeat(n),
        ),
        ("e", "{% block c %}{% endblock %}".to_owned()),
    ];
    assert_eq!(render_within("embeds", templates).unwrap(), "x".repeat(n));
}
