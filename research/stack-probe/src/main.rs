//! Stack probe (research/stack.md): the peak native stack of a twig-rs workload, measured by painting the stack below
//! the current stack pointer, running the workload, and finding the deepest word it overwrote. The painting and the
//! scan read and write below the stack pointer with `unsafe`: this program is not part of the workspace.
//!
//! usage: probe <group>:<kind>[:<phase>] <n> [<n>...]   prints "<workload> <n> <peak bytes>" for each depth n
//!        (`measure.py` runs every workload at two depths and prints the bytes per level)
//!        probe time:<kind> <n>...                       the time of `Environment::compile_source()`
//!        probe phases:<kind> <n>...                     the time of each compile phase
//!
//! groups: compile:<kind>:<parse|visit|codegen|drop|env> with the kinds of `template()`, runtime:<kind> (macro,
//! macro_map, include, block, arrow), value:<kind> (drop, compare, identical, eq, var_dump, var_export, print_r, json,
//! query, debug, serde, tpl_compare, tpl_dump, tpl_print, tpl_sort).

use std::hint::black_box;
use std::sync::Arc;

use twig::deprecation::Deprecation;
use twig::extension::ExtensionSet;
use twig::lltl::{CompileOptions, compile};
use twig::loader::ArrayLoader;
use twig::parser::ParseContext;
use twig::value::{Array, Ignore, Value};
use twig::visitor::{NodeTraverser, OptimizerExtension};
use twig::{Environment, EnvironmentOptions, Source};

const PATTERN: u64 = 0xA5C3_5A3C_96E1_1E69;
const PAINT: usize = 192 << 20;

#[inline(never)]
fn sp() -> usize {
    let x = 0u8;
    black_box(&x) as *const u8 as usize
}

/// Paints `PAINT` bytes below the current stack pointer, runs `f`, returns the peak stack `f` used (bytes below the
/// stack pointer of this function).
#[inline(never)]
#[allow(unsafe_code)]
fn measure(f: &mut dyn FnMut()) -> usize {
    let base = sp() & !7;
    let top = base - 4096;
    let bottom = base - PAINT;
    // downward, page by page, so that every guard page is touched in order
    let mut addr = top;
    while addr > bottom {
        addr -= 8;
        unsafe { std::ptr::write_volatile(addr as *mut u64, PATTERN) };
    }
    black_box(&mut *f)();
    let mut addr = bottom;
    while addr < top {
        let v = unsafe { std::ptr::read_volatile(addr as *const u64) };
        if v != PATTERN {
            return base - addr;
        }
        addr += 8;
    }
    0
}

fn env_set() -> ExtensionSet {
    let mut set = ExtensionSet::with_core_extensions();
    let _ = set.add_extension(Arc::new(OptimizerExtension::new(-1)));
    set
}

fn template(kind: &str, n: usize) -> String {
    match kind {
        "chain" => format!("{{{{ {} }}}}", vec!["(x ? 1 : 2)"; n].join(" ~ ")),
        "concat" => format!("{{{{ {} }}}}", vec!["x"; n].join(" ~ ")),
        "ifs" => format!("{}x{}", "{% if x %}".repeat(n), "{% endif %}".repeat(n)),
        "fors" => format!(
            "{}x{}",
            "{% for i in x %}".repeat(n),
            "{% endfor %}".repeat(n)
        ),
        "parens" => format!("{{{{ {}1{} }}}}", "(".repeat(n), ")".repeat(n)),
        "filters" => format!("{{{{ x{} }}}}", "|upper".repeat(n)),
        "attrs" => format!("{{{{ x{} }}}}", ".y".repeat(n)),
        "arrays" => format!("{{{{ {}1{} }}}}", "[".repeat(n), "]".repeat(n)),
        "unary" => format!("{{{{ {}x }}}}", "not ".repeat(n)),
        "ternary" => format!("{{{{ {}1 }}}}", "x ? 1 : ".repeat(n)),
        _ => panic!("unknown template kind {kind}"),
    }
}

/// Compile phases: parse (no visitors), visitors, codegen, drop.
fn phase(kind: &str, phase: &str, n: usize) -> usize {
    let code = template(kind, n);
    let source = Source::new(code.as_str(), "index");
    let mut deprecations: Vec<Deprecation> = Vec::new();
    let mut parse_set = env_set();
    parse_set.retain_node_visitors(|_| false);
    let parse_ctx = ParseContext::new(parse_set);
    let visit_set = env_set();
    let options = CompileOptions {
        strict_variables: false,
        sandboxed: false,
        debug: false,
        enums: None,
    };
    match phase {
        "parse" => measure(&mut || {
            let module = parse_ctx.parse_template(&source, &mut deprecations);
            std::mem::forget(module);
        }),
        "visit" | "codegen" | "drop" => {
            let mut module = parse_ctx
                .parse_template(&source, &mut deprecations)
                .unwrap();
            let traverser =
                NodeTraverser::new(&visit_set, visit_set.node_visitors().iter().cloned());
            if phase == "visit" {
                let peak =
                    measure(&mut || traverser.traverse(&mut module, &mut deprecations).unwrap());
                std::mem::forget(module);
                return peak;
            }
            traverser.traverse(&mut module, &mut deprecations).unwrap();
            if phase == "codegen" {
                let peak = measure(&mut || {
                    let program = compile(&module, &options, 1, &mut deprecations).unwrap();
                    black_box(program);
                });
                std::mem::forget(module);
                return peak;
            }
            let mut module = Some(module);
            measure(&mut || drop(module.take()))
        }
        "env" => {
            let env = Environment::new(ArrayLoader::new([("index", code.clone())]));
            measure(&mut || {
                let program = env.compile_source(&source);
                black_box(program.is_ok());
            })
        }
        _ => panic!("unknown phase {phase}"),
    }
}

fn runtime(kind: &str, n: usize) -> usize {
    let (templates, main): (Vec<(&str, String)>, &str) = match kind {
        "macro" => (
            vec![(
                "index",
                format!(
                    "{{% macro r(n) %}}{{% if n > 0 %}}{{{{ _self.r(n - 1) }}}}{{% endif %}}{{% endmacro %}}{{{{ _self.r({n}) }}}}."
                ),
            )],
            "index",
        ),
        "macro_map" => (
            vec![(
                "index",
                format!(
                    "{{% macro r(n) %}}{{% if n > 0 %}}{{{{ [n]|map(v => _self.r(v - 1))|join }}}}{{% endif %}}{{% endmacro %}}{{{{ _self.r({n}) }}}}."
                ),
            )],
            "index",
        ),
        "include" => (
            vec![(
                "index",
                format!(
                    "{{% set n = n ?? {n} %}}{{% if n > 0 %}}{{% include 'index' with {{n: n - 1}} %}}{{% else %}}.{{% endif %}}"
                ),
            )],
            "index",
        ),
        "block" => (
            vec![(
                "index",
                format!(
                    "{{% set n = {n} %}}{{% block b %}}{{% if n > 0 %}}{{% set n = n - 1 %}}{{{{ block('b') }}}}{{% else %}}.{{% endif %}}{{% endblock %}}"
                ),
            )],
            "index",
        ),
        "arrow" => (
            vec![(
                "index",
                format!(
                    "{{% set f = (v, f) => v > 0 ? f|invoke(v - 1, f) : 0 %}}{{{{ f|invoke({n}, f) }}}}"
                ),
            )],
            "index",
        ),
        _ => panic!("unknown runtime kind {kind}"),
    };
    let env = Environment::with_options(
        ArrayLoader::new(templates.iter().map(|(n, c)| (n.to_string(), c.clone()))),
        EnvironmentOptions {
            max_depth: 1_000_000,
            ..Default::default()
        },
    );
    // load first, so that compiling is not measured
    let wrapper = env.load(main).unwrap();
    let _ = wrapper.render(Array::new());
    measure(&mut || {
        let out = wrapper.render(Array::new());
        black_box(out.is_ok());
    })
}

/// The peak stack of one render of a template of single operations (`leaf:<name>`), for the red zone: what the
/// largest step between two checks of the stack may need.
fn leaf(kind: &str) -> usize {
    let code = match kind {
        "base" => "{{ 'x' }}",
        "date" => "{{ 'next monday 12:00 +1 week'|date('Y-m-d H:i:s', 'Europe/Vilnius') }}",
        "date_modify" => "{{ date('2024-01-31')|date_modify('last day of next month')|date('Y-m-d') }}",
        "number_format" => "{{ 1234567.891|number_format(2, ',', '.') }}",
        "format" => "{{ '%08.3f|%-10s|%x|%e'|format(3.14159, 'abc', 255, 1.5e300) }}",
        "iconv" => "{{ 'žąsis'|convert_encoding('ISO-8859-13', 'UTF-8')|length }}",
        "escape" => "{{ '<a href=\"x\">é</a>'|e('html_attr') }}{{ '<a>'|e('js') }}{{ 'x y'|e('url') }}{{ 'é'|e('css') }}",
        "matches" => "{{ 'abc' matches '/^a(b)c$/' ? 1 : 0 }}{{ 'abc' matches ('/^a(' ~ 'b)c$/') ? 1 : 0 }}",
        "striptags" => "{{ '<p>x<br/>y</p>'|striptags }}",
        "title" => "{{ 'élan vital'|title }}{{ 'ÀÉÎ'|lower }}",
        "json" => "{{ {a: [1, 2, {b: 'é'}]}|json_encode(constant('JSON_PRETTY_PRINT')) }}",
        "split" => "{{ 'a,b,c'|split(',')|join('-') }}",
        "round" => "{{ 3.14159|round(2) }}{{ 1e300|round(-2) }}",
        "dump" => "{{ dump([1, 'a', {b: 2.5}]) }}",
        "sort" => "{{ [3, 1, 2]|sort((a, b) => a <=> b)|join }}",
        "nl2br" => "{{ 'a
b'|nl2br|spaceless }}",
        _ => panic!("unknown leaf {kind}"),
    };
    let env = Environment::with_options(
        ArrayLoader::new([("index", code)]),
        EnvironmentOptions {
            debug: true,
            ..Default::default()
        },
    );
    env.add_extension(Arc::new(twig::extension::DebugExtension::new())).unwrap();
    let wrapper = env.load("index").unwrap();
    measure(&mut || {
        let out = wrapper.render(Array::new());
        black_box(out.unwrap());
    })
}

fn deep(n: usize) -> Value {
    let mut a = Value::Array(Array::new());
    for _ in 0..n {
        a = Value::Array(Array::from_values([a]));
    }
    a
}

fn values(kind: &str, n: usize) -> usize {
    let a = deep(n);
    let b = deep(n);
    match kind {
        "drop" => {
            let mut a = Some(a);
            measure(&mut || drop(a.take()))
        }
        "compare" => measure(&mut || {
            black_box(twig::value::compare::compare(&a, &b, &mut Ignore).is_ok());
        }),
        "identical" => measure(&mut || {
            black_box(twig::value::compare::identical(&a, &b));
        }),
        "eq" => measure(&mut || {
            black_box(a == b);
        }),
        "var_dump" => measure(&mut || {
            black_box(twig::value::dump::var_dump(&a, &mut Ignore).is_ok());
        }),
        "var_export" => measure(&mut || {
            black_box(twig::value::dump::var_export(&a, &mut Ignore).is_ok());
        }),
        "print_r" => measure(&mut || {
            black_box(twig::value::dump::print_r(&a, &mut Ignore).is_ok());
        }),
        "json" => measure(&mut || {
            black_box(
                twig::value::builtins::format::json_encode_value(&a, 0, 1 << 30, &mut Ignore)
                    .is_ok(),
            );
        }),
        "query" => {
            let data = Value::Array(Array::from_values([a.clone()]));
            measure(&mut || {
                black_box(
                    twig::value::builtins::string::http_build_query(
                        &data,
                        None,
                        None,
                        None,
                        &mut Ignore,
                    )
                    .is_ok(),
                );
            })
        }
        "debug" => measure(&mut || {
            black_box(format!("{a:?}").len());
        }),
        "serde" => {
            let mut j = serde_json::Value::Array(vec![]);
            for _ in 0..n {
                j = serde_json::Value::Array(vec![j]);
            }
            let peak = measure(&mut || {
                black_box(twig::to_value(&j).is_ok());
            });
            std::mem::forget(j);
            peak
        }
        "tpl_compare" | "tpl_dump" | "tpl_print" | "tpl_sort" => {
            let code = match kind {
                "tpl_compare" => "{{ a == b ? 1 : 0 }}",
                "tpl_dump" => "{{ dump(a)|length }}",
                "tpl_print" => "{{ a|json_encode(0, 1000000000)|length }}",
                _ => "{{ [a, b]|sort|length }}",
            };
            let env = Environment::with_options(
                ArrayLoader::new([("index", code)]),
                EnvironmentOptions {
                    debug: true,
                    ..Default::default()
                },
            );
            env.add_extension(Arc::new(twig::extension::DebugExtension::new()))
                .unwrap();
            let wrapper = env.load("index").unwrap();
            let mut ctx = Array::new();
            ctx.insert("a", a.clone());
            ctx.insert("b", b.clone());
            measure(&mut || {
                black_box(wrapper.render(ctx.clone()).is_ok());
            })
        }
        _ => panic!("unknown value kind {kind}"),
    }
}

fn run(workload: &str, n: usize) -> usize {
    let mut parts = workload.split(':');
    let group = parts.next().unwrap();
    let a = parts.next().unwrap_or("");
    let b = parts.next().unwrap_or("");
    match group {
        "compile" => phase(a, b, n),
        "runtime" => runtime(a, n),
        "leaf" => leaf(a),
        "phases" => {
            let code = template(a, n);
            let source = Source::new(code.as_str(), "index");
            let mut deprecations: Vec<Deprecation> = Vec::new();
            let mut parse_set = env_set();
            parse_set.retain_node_visitors(|_| false);
            let parse_ctx = ParseContext::new(parse_set);
            let visit_set = env_set();
            let options = CompileOptions {
                strict_variables: false,
                sandboxed: false,
                debug: false,
                enums: None,
            };
            let t = std::time::Instant::now();
            let mut module = parse_ctx
                .parse_template(&source, &mut deprecations)
                .unwrap();
            let tp = t.elapsed();
            let t = std::time::Instant::now();
            for v in visit_set.node_visitors() {
                let t1 = std::time::Instant::now();
                NodeTraverser::new(&visit_set, [v.clone()])
                    .traverse(&mut module, &mut deprecations)
                    .unwrap();
                eprintln!("  visitor {}: {:?}", v.class_name(), t1.elapsed());
            }
            let tv = t.elapsed();
            let t = std::time::Instant::now();
            let program = compile(&module, &options, 1, &mut deprecations).unwrap();
            let tc = t.elapsed();
            let t = std::time::Instant::now();
            drop(module);
            drop(program);
            let td = t.elapsed();
            eprintln!("{workload} {n}: parse {tp:?} visit {tv:?} codegen {tc:?} drop {td:?}");
            0
        }
        "time" => {
            let code = template(a, n);
            let source = Source::new(code.as_str(), "index");
            let env = Environment::new(ArrayLoader::new([("index", code.clone())]));
            let t = std::time::Instant::now();
            let r = env.compile_source(&source);
            let el = t.elapsed();
            eprintln!(
                "{workload} {n}: {:?} {}",
                el,
                match &r {
                    Ok(_) => "ok".to_string(),
                    Err(e) => e.to_string(),
                }
            );
            el.as_micros() as usize
        }
        "value" => values(a, n),
        _ => panic!("unknown group {group}"),
    }
}

fn on_big_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(PAINT + (64 << 20))
        .spawn(f)
        .unwrap()
        .join()
        .unwrap()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let workload = args[0].clone();
    let sizes: Vec<usize> = args[1..].iter().map(|s| s.parse().unwrap()).collect();
    for n in sizes {
        let w = workload.clone();
        let peak = on_big_stack(move || run(&w, n));
        println!("{workload} {n} {peak}");
    }
}
