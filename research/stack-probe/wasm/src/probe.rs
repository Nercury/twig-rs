use serde::{Serialize, Serializer};
use std::sync::Arc;
use twig::escaper::DefaultStrategy;
use twig::extension::{DebugExtension, StringLoaderExtension, TwigFunction};
use twig::loader::{ArrayLoader, ChainLoader, Loader};
use twig::runtime::{SandboxExtension, SecurityPolicy};
use twig::value::object::{ArrayObject, FetchMode, ObjectBuilder, Param};
use twig::value::{Array, PhpError, Value};
use twig::{Environment, EnvironmentOptions};

/// 0 right output, 3 the limit's error, 4 another error, 5 wrong output
pub type Outcome = (i32, String);

fn nested(n: usize) -> Value {
    (0..n).fold(Value::Array(Array::new()), |v, _| Value::Array(Array::from_values([v])))
}
fn stringable(inner: Value) -> Value {
    ObjectBuilder::new("Wrap")
        .property("inner", inner)
        .stringable(|this, diag| this.read_property(b"inner", FetchMode::Read, diag))
        .build()
        .into()
}
/// its `__toString()` converts the inner object itself
fn converting(inner: Value) -> Value {
    ObjectBuilder::new("Conv")
        .property("inner", inner)
        .stringable(|this, diag| {
            let v = this.read_property(b"inner", FetchMode::Read, diag)?;
            Ok(Value::String(twig::value::convert::to_string(&v, diag)?))
        })
        .build()
        .into()
}
fn aggregate(inner: Value) -> Value {
    Value::Object(ArrayObject::new(Array::from_values([inner])).into_ref())
}
fn node(child: Value) -> Value {
    ObjectBuilder::new("Node").property("child", child).build().into()
}
fn node_in_array(child: Value) -> Value {
    Value::Array(Array::from_values([node(child)]))
}
fn iterable(inner: Value) -> Value {
    ObjectBuilder::new("Agg")
        .iterable(move |_, _| Ok(Array::from_values([inner.clone()])))
        .build()
        .into()
}
fn fold(n: usize, first: Value, f: impl Fn(Value) -> Value) -> Value {
    (0..n).fold(first, |v, _| f(v))
}

/// Host data nested `0` deep, serialized without a real structure (nothing to drop).
struct Seq(usize);
impl Serialize for Seq {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.0 == 0 { s.serialize_i32(1) } else { s.collect_seq([Seq(self.0 - 1)]) }
    }
}
#[derive(Serialize)]
struct Derived<'a> {
    id: u32,
    name: &'a str,
    next: Option<Link>,
}
struct Link(usize);
impl Serialize for Link {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        Derived { id: 1, name: "x", next: (self.0 > 0).then(|| Link(self.0 - 1)) }.serialize(s)
    }
}
#[derive(Serialize)]
enum E {
    V(Box<En>),
    End,
}
struct En(usize);
impl Serialize for En {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.0 == 0 { E::End.serialize(s) } else { E::V(Box::new(En(self.0 - 1))).serialize(s) }
    }
}
struct Map(usize);
impl Serialize for Map {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.0 == 0 { s.serialize_unit() } else { s.collect_map([("k", Map(self.0 - 1))]) }
    }
}
struct SomeN(usize);
impl Serialize for SomeN {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.0 == 0 { s.serialize_unit() } else { s.serialize_some(&SomeN(self.0 - 1)) }
    }
}

fn is_limit(e: &str) -> bool {
    e.contains("Maximum call stack size")
        || e.contains("__toString(): Return value must be of type string")
        || e.contains("nesting level")
}

pub fn kinds() -> Vec<&'static str> {
    SYNTAX.iter().chain(CALLS).chain(VALUES).chain(HOST).copied().collect()
}

pub const SYNTAX: &[&str] = &[
    "parens", "seq", "map", "mapkey", "seqmap", "not", "minus", "concat", "rconcat", "or", "ror", "and", "coalesce",
    "elvis", "ternary", "rternary", "ternaryc", "filters", "filterargs", "default", "defaults", "attrs", "subscripts",
    "subnest", "methods", "methodargs", "attribute", "slices", "calls", "named", "interp", "interpnest", "arrows",
    "arrowfilter", "arrowreduce", "arrowsort", "arrowplain", "spread", "matches", "in", "compare", "pow", "range",
    "defined", "tests", "divisible", "if", "ifcond", "elseif", "for", "forelse", "forseq", "with", "withhash", "set", "setmulti",
    "apply", "applyargs", "blocks", "blockshort", "autoescape", "sandboxtag", "macrodefaults", "embed", "embedwith", "guard",
    "include_e", "include_args", "do", "spaceless", "types", "destruct", "hasevery", "cyclefn", "deepmix",
];
pub const CALLS: &[&str] = &[
    "macro", "macroargs", "macromap", "macrofilter", "macroreduce", "macrosort", "macrofind", "macroimport", "include",
    "includefn", "includeeach", "includecompile", "includecompilefor", "extendseach", "embedeach", "embedself", "block", "blockfn", "parent", "traits",
    "render", "renderstring", "stringtpl", "stringmacro", "arrowself", "hostcall", "hostmethod", "importeach", "macrocapture", "macrofor",
];
pub const VALUES: &[&str] = &[
    "eq", "neq", "sameas", "valin", "sort", "sortcb", "max", "less", "json", "jsonpretty", "url", "urlmix", "merge", "dump", "dumpobj",
    "dumpmix", "dumpall", "agglen", "aggjoin", "aggprint", "iterables", "string", "stringconv", "stringconcat", "objeq", "objcmp", "objarreq", "filterchain", "mapchain",
    "printarr", "columnar", "replace", "joinnest", "batch", "date", "datemod", "dateinterval", "regex", "regexu", "regexi", "format", "numfmt",
    "built", "builtobj", "slicechain", "tojsonobj", "tdropchain", "tarrows", "tarrowlist", "tarrowctx", "escapejs", "convertenc", "sortbig", "shufflernd", "templatedeep",
];
pub const HOST: &[&str] = &[
    "h_eq", "h_debug", "h_debugalt", "h_debugobj", "h_dropobj", "h_dropmix", "h_droparr", "h_dropagg", "h_dropiter", "h_seq", "h_struct",
    "h_enum", "h_map", "h_some", "h_phperr", "h_phperrdbg", "h_twigerr", "h_twigerrdbg", "h_chain", "h_chaindrop", "h_vardump",
    "h_varexport", "h_printr", "h_dropiterarr", "h_dropheavy", "h_dropaccess", "h_dropboxed", "h_droptree", "h_droplist", "h_dropown", "h_dropboxes", "h_dropmenu", "h_dropmenu2", "h_dropmenu3", "h_dropmenu4", "h_errmix", "h_errmixdbg", "h_iterchain", "x_wide", "x_objects", "x_loop", "x_flat", "x_long", "x_calls",
];

struct Case {
    templates: Vec<(String, String)>,
    expected: Option<String>,
}

fn syntax(kind: &str, n: usize) -> Option<(String, String)> {
    let around = |open: &str, inner: &str, close: &str| format!("{}{inner}{}", open.repeat(n), close.repeat(n));
    let p = |code: String| format!("{{{{ {code} }}}}");
    let one = |code: String| Some((p(format!("{code} ? 1 : 0")), "1".to_string()));
    Some(match kind {
        "parens" => (p(around("(", "1", ")")), "1".into()),
        "seq" => (p(format!("{}|length", around("[", "1", "]"))), "1".into()),
        "map" => (p(format!("{}|length", around("{a: ", "1", "}"))), "1".into()),
        "mapkey" => (p(format!("{}|length", around("{(t ~ ", "1", "): 1}|length"))), "1".into()),
        "seqmap" => (p(format!("{}|length", around("[{a: ", "1", "}]"))), "1".into()),
        "not" => return one(format!("{}t", "not not ".repeat(n))),
        "minus" => (p(format!("{}1", "- -".repeat(n))), "1".into()),
        "concat" => (p(vec!["t"; n + 1].join(" ~ ")), "1".repeat(n + 1)),
        "rconcat" => (p(around("(t ~ ", "t", ")")), "1".repeat(n + 1)),
        "or" => return one(format!("({})", vec!["t"; n + 1].join(" or "))),
        "ror" => return one(around("(f or ", "t", ")")),
        "and" => return one(around("(t and ", "t", ")")),
        "coalesce" => (p(around("(u ?? ", "'x'", ")")), "x".into()),
        "elvis" => (p(around("(f ?: ", "'x'", ")")), "x".into()),
        "ternary" => (p(around("(t ? ", "'x'", " : 0)")), "x".into()),
        "rternary" => (p(format!("{}'x'", "f ? 0 : ".repeat(n))), "x".into()),
        "ternaryc" => (p(around("(", "'x'", " ? 't' : 0)")), "t".into()),
        "filters" => (p(format!("'a'{}", "|upper".repeat(n))), "A".into()),
        "filterargs" => (p(around("'a'|replace({b: ", "'c'", "})")), "a".into()),
        "default" => (p(format!("u{}|default('x')", "|default(u)".repeat(n))), "x".into()),
        "defaults" => (p(around("u|default(", "'x'", ")")), "x".into()),
        "attrs" => (format!("[{}]", p(format!("t{}", ".y".repeat(n)))), "[]".into()),
        "subscripts" => (format!("[{}]", p(format!("t{}", "[0]".repeat(n)))), "[]".into()),
        "subnest" => (p(around("i[", "0", "]")), "0".into()),
        "methods" => (p(format!("o{}.id", ".me()".repeat(n))), "7".into()),
        "methodargs" => (p(around("o.echo(", "'x'", ")")), "x".into()),
        "attribute" => (p(format!("{}.id", around("attribute(", "o", ", 'me')"))), "7".into()),
        "slices" => (p(format!("'abc'{}", "[0:3]".repeat(n))), "abc".into()),
        "calls" => (p(around("max(0, ", "1", ")")), "1".into()),
        "named" => (p(around("'x'|default(default=", "1", ")")), "x".into()),
        "interp" => (p(format!("\"{}\"", "#{t}".repeat(n))), "1".repeat(n)),
        "interpnest" => (p(around("\"#{", "t", "}\"")), "1".into()),
        "arrows" => (p(format!("{}|length", around("[1]|map(v => ", "[1]", ")"))), "1".into()),
        "arrowfilter" => (p(format!("{}|length", around("[1]|filter(v => ", "[1]", ")"))), "1".into()),
        "arrowreduce" => (p(around("[1]|reduce((c, v) => ", "3", ", 0)")), "3".into()),
        "arrowsort" => (p(format!("{}|length", around("[1, 2]|sort((a, b) => ", "[1]", "|length)"))), "2".into()),
        "arrowplain" => (p(format!("[{}]|length", around("(x => ", "1", ")"))), "1".into()),
        "spread" => (p(format!("{}|length", around("[...", "[1]", "]"))), "1".into()),
        "matches" => return one(around("(t matches '/1/' and ", "t", ")")),
        "in" => return one(around("(t in [t, ", "t", "])")),
        "compare" => return one(around("(0 < ", "1", ")")),
        "pow" => (p(format!("{}1", "1 ** ".repeat(n))), "1".into()),
        "range" => (p(format!("{}|length", around("(1..", "1", "|length)"))), "1".into()),
        "defined" => return one(around("(t is defined and ", "t", ")")),
        "tests" => return one(around("(", "t", " is not same as(2))")),
        "divisible" => return one(around("(4 is divisible by(", "2", " ? 2 : 1))")),
        "if" => (around("{% if t %}", "x", "{% endif %}"), "x".into()),
        "ifcond" => (format!("{{% if {} %}}x{{% endif %}}", around("(t and ", "t", ")")), "x".into()),
        "elseif" => (format!("{{% if f %}}{}{{% else %}}x{{% endif %}}", "{% elseif f %}".repeat(n)), "x".into()),
        "for" => (around("{% for i in [1] %}", "x", "{% endfor %}"), "x".into()),
        "forelse" => (around("{% for i in [] %}{% else %}", "x", "{% endfor %}"), "x".into()),
        "forseq" => (format!("{{% for i in {} %}}x{{% endfor %}}", around("[", "1", "]")), "x".into()),
        "with" => (around("{% with %}", "x", "{% endwith %}"), "x".into()),
        "withhash" => (around("{% with {a: t} only %}", "x", "{% endwith %}"), "x".into()),
        "set" => (around("{% set s %}", "x", "{% endset %}"), "".into()),
        "setmulti" => (format!("{{% set a, b = {}, 1 %}}{{{{ b }}}}", around("[", "1", "]")), "1".into()),
        "apply" => (around("{% apply upper %}", "x", "{% endapply %}"), "X".into()),
        "applyargs" => (around("{% apply replace({a: 'b'})|upper|lower %}", "x", "{% endapply %}"), "x".into()),
        "blocks" => (
            (0..n).map(|i| format!("{{% block b{i} %}}")).collect::<String>() + "x" + &"{% endblock %}".repeat(n),
            "x".into(),
        ),
        "blockshort" => (format!("{{% block b {} %}}", around("(", "1", ")")), "1".into()),
        "autoescape" => (around("{% autoescape 'html' %}", "{{ '<' }}", "{% endautoescape %}"), "<".into()),
        "sandboxtag" => (around("{% if t %}{% autoescape 'js' %}", "x", "{% endautoescape %}{% endif %}"), "x".into()),
        "macrodefaults" => (
            format!("{{% macro m(a = {}) %}}{{{{ a|length }}}}{{% endmacro %}}{{{{ _self.m() }}}}", around("[", "1", "]")),
            "1".into(),
        ),
        "embed" => (
            around("{% embed 'base' only %}{% block b %}", "x", "{% endblock %}{% endembed %}"),
            "x".into(),
        ),
        "embedwith" => (
            around("{% embed 'base' with {a: [1, 2]} %}{% block b %}{% if t %}", "x", "{% endif %}{% endblock %}{% endembed %}"),
            "x".into(),
        ),
        "guard" => (around("{% guard filter upper %}", "x", "{% endguard %}"), "x".into()),
        "include_e" => (p(around("include('echo', {x: ", "'x'", "})")), "x".into()),
        "include_args" => (format!("{{% include 'echo' with {{x: {}}} %}}", around("(", "'x'", ")")), "x".into()),
        "do" => (format!("{{% do {} %}}x", around("[", "1", "]")), "x".into()),
        "spaceless" => (around("{% apply spaceless %}{% if t %}", "x", "{% endif %}{% endapply %}"), "x".into()),
        "types" => (format!("{{% types {{{}}} %}}x", vec!["a: 'b'"; n].join(", ")), "x".into()),
        "destruct" => (format!("{{% do {}1 %}}{{{{ z }}}}", "z = ".repeat(n)), "1".into()),
        "hasevery" => return one(around("([1] has every(x => ", "t", "))")),
        "cyclefn" => (p(around("cycle([1, 1], ", "1", ")")), "1".into()),
        "deepmix" => (
            around("{% for i in [1]|filter(v => t ? (v > 0 and true) : false) %}{% set a = [i, {b: i}] %}{% if a[0] == 1 %}", "x", "{% endif %}{% endfor %}"),
            "x".into(),
        ),
        _ => return None,
    })
}

fn calls(kind: &str, n: usize) -> Option<Case> {
    let index = |code: String, expected: &str| Case {
        templates: vec![("index".into(), code)],
        expected: Some(expected.into()),
    };
    let body = |inner: &str| {
        format!("{{% macro r(n) %}}{{% if n > 0 %}}{inner}{{% else %}}.{{% endif %}}{{% endmacro %}}{{{{ _self.r({n}) }}}}")
    };
    Some(match kind {
        "macro" => index(body("{{ _self.r(n - 1) }}"), "."),
        "macroargs" => index(body("{{ _self.r(max(0, min(n - 1, 100000))) }}"), "."),
        "macromap" => index(body("{{ [n]|map(v => _self.r(v - 1))|join|raw }}"), "."),
        "macrofilter" => index(body("{{ [n]|filter(v => _self.r(v - 1))|length > 0 ? '.' : '!' }}"), "."),
        "macroreduce" => index(body("{{ [n]|reduce((c, v) => c ~ _self.r(v - 1), '')|raw }}"), "."),
        "macrosort" => index(body("{{ ([n, n]|sort((a, b) => _self.r(a - 1)|length - 1))|length == 2 ? '.' : '!' }}"), "."),
        "macrofind" => index(body("{{ [n]|find(v => _self.r(v - 1)) ? '.' : '!' }}"), "."),
        "macroimport" => index(body("{% import _self as m %}{{ m.r(n - 1) }}"), "."),
        "macrocapture" => index(body("{% set x %}{% apply lower %}{{ _self.r(n - 1) }}{% endapply %}{% endset %}{{ x }}"), "."),
        "macrofor" => index(body("{% for i in [n] %}{% with {n: i} %}{{ _self.r(n - 1) }}{% endwith %}{% endfor %}"), "."),
        "include" => index(
            format!("{{% set n = n ?? {n} %}}{{% if n > 0 %}}{{% include 'index' with {{n: n - 1}} %}}{{% else %}}.{{% endif %}}"),
            ".",
        ),
        "includefn" => index(
            format!("{{% set n = n ?? {n} %}}{{% if n > 0 %}}{{{{ include('index', {{n: n - 1}}) }}}}{{% else %}}.{{% endif %}}"),
            ".",
        ),
        "embedself" => index(
            format!("{{% set n = n ?? {n} %}}{{% block b %}}{{% if n > 0 %}}{{% embed 'index' with {{n: n - 1}} %}}{{% endembed %}}{{% else %}}.{{% endif %}}{{% endblock %}}"),
            ".",
        ),
        // every template is compiled at the bottom of the calls so far
        "includeeach" | "extendseach" | "embedeach" | "importeach" | "traits" => {
            let mut templates: Vec<(String, String)> = (0..n)
                .map(|i| {
                    let next = i + 1;
                    let code = match kind {
                        "includeeach" => format!("{{% if t %}}{{% for i in [1] %}}{{% include 't{next}' %}}{{% endfor %}}{{% endif %}}"),
                        "extendseach" => format!("{{% extends 't{next}' %}}{{% block b %}}{{{{ parent() }}}}{{% endblock %}}"),
                        "embedeach" => format!("{{% embed 't{next}' %}}{{% endembed %}}"),
                        "importeach" => format!("{{% macro m() %}}{{% import 't{next}' as x %}}{{{{ x.m() }}}}{{% endmacro %}}{{% if t is defined %}}{{{{ _self.m() }}}}{{% endif %}}"),
                        _ => format!("{{% use 't{next}' %}}"),
                    };
                    (format!("t{i}"), code)
                })
                .collect();
            templates.push((
                format!("t{n}"),
                match kind {
                    "importeach" => "{% macro m() %}.{% endmacro %}{{ _self.m() }}".into(),
                    "traits" => "{% block b %}.{% endblock %}".into(),
                    _ => "{% block b %}.{% endblock %}".into(),
                },
            ));
            templates.push((
                "index".into(),
                if kind == "traits" { "{% use 't0' %}{{ block('b') }}".into() } else { "{% include 't0' %}".into() },
            ));
            Case { templates, expected: Some(".".into()) }
        }
        // a template of 60 nested tags (or as many parentheses) compiled at the bottom of n macro calls
        "includecompile" | "includecompilefor" => {
            let deep = if kind == "includecompile" {
                format!("{{{{ {}1{} }}}}", "(".repeat(60), ")".repeat(60))
            } else {
                format!("{}1{}", "{% for i in [1] %}".repeat(30), "{% endfor %}".repeat(30))
            };
            let code = format!(
                "{{% macro r(n) %}}{{% if n > 0 %}}{{{{ _self.r(n - 1) }}}}{{% else %}}{{{{ include('deep') }}}}{{% endif %}}{{% endmacro %}}{{{{ _self.r({n}) }}}}"
            );
            Case { templates: vec![("index".into(), code), ("deep".into(), deep)], expected: Some("1".into()) }
        }
        "block" => index(
            format!("{{% set n = {n} %}}{{% block b %}}{{% if n > 0 %}}{{% set n = n - 1 %}}{{{{ block('b') }}}}{{% else %}}.{{% endif %}}{{% endblock %}}"),
            ".",
        ),
        "blockfn" => index(
            format!("{{% set n = n ?? {n} %}}{{% block b %}}{{% if n > 0 %}}{{% set n = n - 1 %}}{{{{ block('b', 'index') }}}}{{% else %}}.{{% endif %}}{{% endblock %}}"),
            ".",
        ),
        "parent" => {
            let mut templates: Vec<(String, String)> = (0..n)
                .map(|i| (format!("t{i}"), format!("{{% extends 't{}' %}}{{% block b %}}{{{{ parent() }}}}{{% endblock %}}", i + 1)))
                .collect();
            templates.push((format!("t{n}"), "{% block b %}.{% endblock %}".into()));
            templates.push(("index".into(), "{% extends 't0' %}".into()));
            Case { templates, expected: Some(".".into()) }
        }
        "render" => index(
            format!("{{% set n = n ?? {n} %}}{{% if n > 0 %}}{{{{ again(n - 1)|raw }}}}{{% else %}}.{{% endif %}}"),
            ".",
        ),
        "renderstring" => index(
            format!("{{% set n = n ?? {n} %}}{{% if n > 0 %}}{{{{ againstr(n - 1)|raw }}}}{{% else %}}.{{% endif %}}"),
            ".",
        ),
        "stringtpl" => index(
            format!("{{% set s = \"{{% if n > 0 %}}{{{{ include(template_from_string(s ~ ' '), {{n: n - 1, s: s ~ ' '}}) }}}}{{% else %}}.{{% endif %}}\" %}}{{{{ include(template_from_string(s), {{n: {n}}}) }}}}"),
            ".",
        ),
        "stringmacro" => index(body("{{ include(template_from_string('{% import \"index2\" as i %}{{ i.r(n) }}'), {n: n - 1})|raw }}"), "."),
        "arrowself" => index(
            format!("{{% set g = (h, n) => n > 0 ? callit(h, h, n - 1) : '.' %}}{{{{ callit(g, g, {n}) }}}}"),
            ".",
        ),
        "hostcall" => index(body("{{ through(_self.r(n - 1)) }}"), "."),
        "hostmethod" => index(
            format!("{{% set n = n ?? {n} %}}{{% if n > 0 %}}{{{{ o.echo(include('index', {{n: n - 1}}))|raw }}}}{{% else %}}.{{% endif %}}"),
            ".",
        ),
        _ => return None,
    })
}

const ALL: &str = "a, b, g, s, sc, p, q, c, it, pm, qm, big, i, deepcode, rx";

fn values(kind: &str, n: usize) -> Option<(String, Option<&'static str>)> {
    let e = |code: &str, expected: &'static str| Some((format!("{{{{ {code} }}}}"), Some(expected)));
    match kind {
        "eq" => e("a == b ? 1 : 0", "1"),
        "neq" => e("a != b ? 1 : 0", "0"),
        "sameas" => e("a is same as(b) ? 1 : 0", "1"),
        "valin" => e("a in [b] ? 1 : 0", "1"),
        "sort" => e("[a, b]|sort|length", "2"),
        "sortcb" => e("[a, b]|sort((x, y) => x <=> y)|length", "2"),
        "max" => e("max(a, b)|length", "1"),
        "less" => e("a < b ? 1 : 0", "0"),
        "json" => e("a|json_encode(0, 100000)|length > 1 ? 1 : 0", "1"),
        "jsonpretty" => e("a|json_encode(128, 100000)|length > 1 ? 1 : 0", "1"),
        "url" => e("a|url_encode|length", "0"),
        "urlmix" => e("{x: [a, pm]}|url_encode|length > 0 ? 1 : 1", "1"),
        "merge" => e("a|merge(b)|length", "2"),
        "dump" => e("dump(a)|length > 10 ? 1 : 0", "1"),
        "dumpobj" => e("dump(p)|length > 10 ? 1 : 0", "1"),
        "dumpmix" => e("dump(pm)|length > 10 ? 1 : 0", "1"),
        "dumpall" => e("dump()|length > 10 ? 1 : 0", "1"),
        "agglen" => e("g|length", "1"),
        "aggjoin" => e("g|slice(0, 1)|length", "1"),
        "aggprint" => e("g is iterable ? 1 : 0", "1"),
        "iterables" => e("it|length", "1"),
        "string" => e("s", "leaf"),
        "stringconv" => e("sc", "leaf"),
        "stringconcat" => e("('x' ~ s ~ s)|length", "9"),
        "objeq" => e("p == q ? 1 : 0", "1"),
        "objcmp" => e("p <=> q", "0"),
        "objarreq" => e("pm == qm ? 1 : 0", "1"),
        "filterchain" => Some((
            format!("{{% for i in 1..{n} %}}{{% set c = c|filter(v => true) %}}{{% endfor %}}{{% for v in c %}}{{{{ v }}}}{{% endfor %}}"),
            Some("1"),
        )),
        "mapchain" => Some((
            format!("{{% for i in 1..{n} %}}{{% set c = c|filter(v => true)|map(v => v) %}}{{% endfor %}}{{% for v in c %}}{{{{ v }}}}{{% endfor %}}"),
            Some("1"),
        )),
        "printarr" => e("[a]|join('')|length", "5"),
        "columnar" => e("[{x: a}]|column('x')|length", "1"),
        "replace" => e("'abc'|replace({a: 'b'})", "bbc"),
        "joinnest" => e("[s, s]|join(',')", "leaf,leaf"),
        "batch" => e("[a, b]|batch(1)|length", "2"),
        "date" => e("'2024-02-29 12:00:00'|date('Y-m-d', 'Europe/Vilnius')", "2024-02-29"),
        "datemod" => e("date('2024-02-29 12:00 Europe/Vilnius')|date_modify('last day of next month')|date('Y-m-d')", "2024-03-31"),
        "dateinterval" => e("date('2024-02-29').diff(date('2023-01-01'))|date('%a')", "424"),
        "regex" => e("'a' matches rx ? 1 : 0", "1"),
        "regexu" => e("'a' matches (rx ~ 'u') ? 1 : 0", "1"),
        "regexi" => e("'a' matches (rx ~ 'iu') ? 1 : 0", "1"),
        "format" => e("'%05.2f %s'|format(3.14159, 'x')", "03.14 x"),
        "numfmt" => e("1234567.891|number_format(2, ',', '.')", "1.234.567,89"),
        "built" => Some((
            format!("{{% set x = [] %}}{{% for i in 1..{n} %}}{{% set x = [x] %}}{{% endfor %}}{{{{ x|length }}}}"),
            Some("1"),
        )),
        "builtobj" => Some((
            format!("{{% set x = [] %}}{{% for i in 1..{n} %}}{{% set x = [c|filter(v => true), x] %}}{{% endfor %}}{{{{ x|length }}}}"),
            Some("2"),
        )),
        "tdropchain" => Some((format!("{{% for i in 1..{n} %}}{{% set c = c|filter(v => true) %}}{{% endfor %}}x"), Some("x"))),
        "tarrows" => Some((format!("{{% set g = 1 %}}{{% for i in 1..{n} %}}{{% set g = v => g %}}{{% endfor %}}x"), Some("x"))),
        "tarrowlist" => Some((format!("{{% set x = 1 %}}{{% for i in 1..{n} %}}{{% set x = [[v => x], c|filter(v => true)] %}}{{% endfor %}}x"), Some("x"))),
        "tarrowctx" => Some((format!("{{% set c = [c] %}}{{% for i in 1..{n} %}}{{% set c = [c[0]|filter(v => c)] %}}{{% endfor %}}x"), Some("x"))),
        "slicechain" => e("big|slice(1, 3)|length", "3"),
        "tojsonobj" => e("pm|json_encode(0, 100000) ? 1 : 1", "1"),
        "escapejs" => e("'<a>'|e('js')", "\\u003Ca\\u003E"),
        "convertenc" => e("'abc'|convert_encoding('UTF-8', 'UTF-8')", "abc"),
        "sortbig" => e("big|sort((x, y) => y <=> x)|first", "499"),
        "shufflernd" => e("random([1, 1])", "1"),
        "templatedeep" => e("include(template_from_string(deepcode))", "1"),
        _ => None,
    }
}

fn environment(templates: Vec<(String, String)>, every: bool) -> Environment {
    let env = Environment::with_options(
        ArrayLoader::new(templates),
        EnvironmentOptions {
            autoescape: if every { DefaultStrategy::html() } else { DefaultStrategy::Disabled },
            debug: true,
            max_depth: 1_000_000,
            ..Default::default()
        },
    );
    env.add_extension(Arc::new(DebugExtension::new())).unwrap();
    env.add_extension(Arc::new(StringLoaderExtension::new())).unwrap();
    if every {
        env.add_extension(Arc::new(SandboxExtension::new(Arc::new(SecurityPolicy::new()), false))).unwrap();
    }
    let inner = env.clone();
    env.add_function(TwigFunction::from_fn("again", ["n".into()], move |_, args| {
        let mut context = Array::new();
        context.insert("n", args[0].clone());
        inner.render("index", context).map_err(|e| PhpError::error(e.to_string()).into())
    }))
    .unwrap();
    let inner = env.clone();
    env.add_function(TwigFunction::from_fn("againstr", ["n".into()], move |_, args| {
        let mut context = Array::new();
        context.insert("n", args[0].clone());
        let code = "{% if n > 0 %}{{ againstr(n - 1)|raw }}{% else %}.{% endif %}";
        inner.render_string(code, context).map_err(|e| PhpError::error(e.to_string()).into())
    }))
    .unwrap();
    env.add_function(TwigFunction::from_fn("through", ["n".into()], move |_, args| Ok(args[0].clone()))).unwrap();
    env
}

fn host(kind: &str, n: usize) -> Option<Outcome> {
    let ok = |b: bool, s: String| Some((if b { 0 } else { 5 }, s));
    let limit = |e: String| Some((if is_limit(&e) { 3 } else { 4 }, e));
    match kind {
        "h_eq" => {
            let (a, b) = (nested(n), nested(n));
            ok(a == b, "eq".into())
        }
        "h_debug" => {
            let s = format!("{:?}", nested(n));
            ok(s.contains('{'), s.len().to_string())
        }
        "h_debugalt" => {
            let s = format!("{:#?}", nested(n));
            ok(s.contains('{'), s.len().to_string())
        }
        "h_debugobj" => {
            let s = format!("{:?}", fold(n, Value::Int(1), node_in_array));
            ok(s.len() > 1, s.len().to_string())
        }
        "h_dropobj" | "h_dropmix" | "h_dropagg" | "h_dropiter" => {
            let alive = Arc::new(());
            let held = Arc::clone(&alive);
            let v = fold(n, Value::Null, move |child| {
                let held = Arc::clone(&held);
                let object: Value = ObjectBuilder::new("Node")
                    .property("child", child)
                    .stringable(move |_, _| {
                        let _ = &held;
                        Ok(Value::Null)
                    })
                    .build()
                    .into();
                match kind {
                    "h_dropobj" => object,
                    "h_dropmix" => Value::Array(Array::from_values([object, Value::Int(1)])),
                    "h_dropagg" => aggregate(object),
                    _ => iterable(object),
                }
            });
            let before = Arc::strong_count(&alive);
            drop(v);
            let after = Arc::strong_count(&alive);
            ok(before == n + 1 && after == 1, format!("{before} {after}"))
        }
        "h_droparr" => {
            drop(nested(n));
            ok(true, "dropped".into())
        }
        "h_seq" | "h_struct" | "h_enum" | "h_map" | "h_some" => {
            let r = match kind {
                "h_seq" => twig::to_value(&Seq(n)),
                "h_struct" => twig::to_value(&Link(n)),
                "h_enum" => twig::to_value(&En(n)),
                "h_map" => twig::to_value(&Map(n)),
                _ => twig::to_value(&SomeN(n)),
            };
            match r {
                Ok(_) => ok(true, "value".into()),
                Err(e) => limit(e.to_string()),
            }
        }
        "h_phperr" | "h_phperrdbg" => {
            let mut e = PhpError::error("first");
            for _ in 0..n {
                e = PhpError::error("next").with_previous(e);
            }
            let s = if kind == "h_phperr" { e.to_string() } else { format!("{e:#?}") };
            ok(s.contains("next"), s.len().to_string())
        }
        "h_twigerr" | "h_twigerrdbg" => {
            let mut e = twig::Error::runtime("first");
            for _ in 0..n {
                e = twig::Error::runtime("next").with_previous(e);
            }
            let s = if kind == "h_twigerr" { e.to_string() } else { format!("{e:?}") };
            ok(s.contains("next"), s.len().to_string())
        }
        "h_chain" | "h_chaindrop" => {
            let mut loader: Arc<dyn Loader> = Arc::new(ArrayLoader::new([("index", "x")]));
            for _ in 0..n {
                loader = Arc::new(ChainLoader::new([loader]));
            }
            if kind == "h_chaindrop" {
                drop(loader);
                return ok(true, "dropped".into());
            }
            let env = Environment::with_shared_loader(loader, EnvironmentOptions::default());
            match env.render("index", Array::new()) {
                Ok(o) => ok(o == "x", o),
                Err(e) => limit(e.to_string()),
            }
        }
        "h_vardump" => match twig::value::dump::var_dump(&fold(n, Value::Int(1), node_in_array), &mut twig::value::Ignore) {
            Ok(o) => ok(true, o.as_bytes().len().to_string()),
            Err(e) => limit(e.to_string()),
        },
        "h_varexport" => match twig::value::dump::var_export(&nested(n), &mut twig::value::Ignore) {
            Ok(o) => ok(true, o.as_bytes().len().to_string()),
            Err(e) => limit(e.to_string()),
        },
        "h_printr" => match twig::value::dump::print_r(&nested(n), &mut twig::value::Ignore) {
            Ok(o) => ok(true, o.as_bytes().len().to_string()),
            Err(e) => limit(e.to_string()),
        },
        "h_dropiterarr" | "h_dropheavy" | "h_dropaccess" | "h_dropboxed" | "h_droptree" | "h_droplist" | "h_dropown" | "h_dropboxes" | "h_dropmenu" | "h_dropmenu2" | "h_dropmenu3" | "h_dropmenu4" => {
            let alive = Arc::new(());
            let held = Arc::clone(&alive);
            let v = fold(n, Value::Null, move |child| {
                let held = Arc::clone(&held);
                match kind {
                    "h_dropiterarr" => ObjectBuilder::new("Agg")
                        .iterable(move |_, _| {
                            let _ = &held;
                            Ok(Array::from_values([child.clone()]))
                        })
                        .build()
                        .into(),
                    "h_dropheavy" => {
                        let inner = Value::Array(Array::from_values([child, Value::Int(1)]));
                        let object: Value = ObjectBuilder::new("Agg")
                            .iterable(move |_, _| {
                                let _ = &held;
                                Ok(Array::from_values([inner.clone()]))
                            })
                            .build()
                            .into();
                        Value::Array(Array::from_values([Value::Array(Array::from_values([object, Value::Int(2)]))]))
                    }
                    "h_dropaccess" => {
                        let inner = Value::Array(Array::from_values([child, Value::Int(1)]));
                        ObjectBuilder::new("Acc")
                            .array_access(move |_, _, _| {
                                let _ = &held;
                                Ok(Some(inner.clone()))
                            })
                            .build()
                            .into()
                    }
                    // a host's tree: a node object holds its children by name
                    "h_droptree" => {
                        let children = Arc::new(std::sync::RwLock::new(std::collections::BTreeMap::from([("child".to_string(), child)])));
                        ObjectBuilder::new("Tree")
                            .array_access(move |_, _, _| {
                                let _ = &held;
                                Ok(children.read().unwrap().get("child").cloned())
                            })
                            .build()
                            .into()
                    }
                    // a list of children, each an array of the host
                    "h_droplist" => {
                        let children = std::collections::HashMap::from([("child".to_string(), vec![Value::Array(Array::from_values([child]))])]);
                        ObjectBuilder::new("List")
                            .array_access(move |_, _, _| {
                                let _ = &held;
                                Ok(children.get("child").and_then(|c| c.first().cloned()))
                            })
                            .build()
                            .into()
                    }
                    // a site's menu as a host may model it: every page object holds the menu below it
                    "h_dropmenu" | "h_dropmenu2" | "h_dropmenu3" | "h_dropmenu4" => {
                        use std::collections::{BTreeMap, HashMap};
                        #[allow(dead_code)]
                        struct Menu { title: String, sections: BTreeMap<String, Section> }
                        #[allow(dead_code)]
                        struct Section { items: Vec<Item> }
                        #[allow(dead_code)]
                        struct Item { label: String, target: Option<Box<Target>> }
                        #[allow(dead_code)]
                        enum Target { Url(String), Page(Arc<Page>) }
                        #[allow(dead_code)]
                        struct Page { slug: String, data: HashMap<String, Value>, children: Option<Arc<Children>> }
                        #[allow(dead_code)]
                        struct Children { list: Vec<Value> }
                        let page = if kind == "h_dropmenu4" {
                            Page { slug: "p".into(), data: HashMap::new(), children: Some(Arc::new(Children { list: vec![child] })) }
                        } else {
                            Page { slug: "p".into(), data: HashMap::from([("page".to_string(), child)]), children: None }
                        };
                        let item = Item { label: "i".into(), target: Some(Box::new(Target::Page(Arc::new(page)))) };
                        let menu = Menu { title: "m".into(), sections: BTreeMap::from([("main".to_string(), Section { items: vec![item] })]) };
                        let menu = Arc::new(std::sync::RwLock::new(menu));
                        if matches!(kind, "h_dropmenu3" | "h_dropmenu4") {
                            // `page.title`, `page.main`: read from the model
                            let object: Value = ObjectBuilder::new("Page")
                                .array_access(move |_, name, _| {
                                    let _ = &held;
                                    let menu = menu.read().unwrap();
                                    Ok((*name == Value::from("title")).then(|| Value::from(menu.title.as_str())))
                                })
                                .build()
                                .into();
                            return Value::Array(Array::from_values([object]));
                        }
                        let object: Value = ObjectBuilder::new("Page")
                            .property("title", "m")
                            .method("title", [], move |_, _, _| {
                                let _ = &held;
                                Ok(menu.read().unwrap().title.clone())
                            })
                            .build()
                            .into();
                        if kind == "h_dropmenu" { object } else { Value::Array(Array::from_values([object])) }
                    }
                    // the host's own implementation of `Object`
                    "h_dropown" => {
                        #[allow(dead_code)]
                        struct Children(std::collections::HashMap<String, Vec<Value>>);
                        #[allow(dead_code)]
                        struct State { children: Option<Box<Children>>, name: String }
                        let state = Arc::new(std::sync::Mutex::new(State {
                            children: Some(Box::new(Children(std::collections::HashMap::from([("child".to_string(), vec![Value::Array(Array::from_values([child]))])])))),
                            name: String::new(),
                        }));
                        ObjectBuilder::new("Own")
                            .stringable(move |_, _| {
                                let _ = &held;
                                Ok(state.lock().unwrap().name.as_str().to_owned())
                            })
                            .build()
                            .into()
                    }
                    // `n` of them hold ten boxes each
                    "h_dropboxes" => {
                        type B<T> = Box<Option<T>>;
                        let boxed: B<B<B<B<B<B<B<B<B<B<Value>>>>>>>>>> = Box::new(Some(Box::new(Some(Box::new(Some(Box::new(Some(Box::new(Some(
                            Box::new(Some(Box::new(Some(Box::new(Some(Box::new(Some(Box::new(Some(child)))))))))),
                        ))))))))));
                        ObjectBuilder::new("Boxes")
                            .stringable(move |_, _| {
                                let _ = (&held, &boxed);
                                Ok(Value::Null)
                            })
                            .build()
                            .into()
                    }
                    _ => {
                        // what a host may capture: a boxed enum in a mutex in an option in an Arc
                        enum Held {
                            One(Option<Box<(Vec<Value>, String)>>),
                        }
                        let boxed = Arc::new(std::sync::Mutex::new(Some(Box::new(Held::One(Some(Box::new((vec![Value::Array(Array::from_values([child]))], String::new()))))))));
                        ObjectBuilder::new("Box")
                            .stringable(move |_, _| {
                                let _ = &held;
                                let guard = boxed.lock().unwrap();
                                let Some(Held::One(Some(b))) = guard.as_deref() else { return Ok(Value::Null) };
                                Ok(b.0[0].clone())
                            })
                            .build()
                            .into()
                    }
                }
            });
            let before = Arc::strong_count(&alive);
            drop(v);
            let after = Arc::strong_count(&alive);
            ok(before >= n + 1 && after == 1, format!("{before} {after}"))
        }
        // speed: `n` things side by side
        "x_wide" => {
            drop(Value::Array(Array::from_values((0..n).map(|i| {
                Value::Array(Array::from_values([Value::Int(i as i64), Value::Array(Array::from_values([Value::Null]))]))
            }))));
            ok(true, "dropped".into())
        }
        "x_objects" => {
            drop(Value::Array(Array::from_values((0..n).map(|i| node_in_array(Value::Int(i as i64))))));
            ok(true, "dropped".into())
        }
        "x_loop" | "x_flat" | "x_long" | "x_calls" => {
            let code = match kind {
                "x_loop" => format!("{{% for i in 1..{n} %}}{{% set x = [i, [i, {{a: i}}]]|merge([1]) %}}{{% endfor %}}x"),
                "x_flat" => format!("{}x", "{% if t %}{% set y = [1, {a: (t ~ 'b')|upper}]|length > (1 + 2) ? 3 : 4 %}{% endif %}".repeat(n)),
                "x_long" => format!("{{% set y = [{}] %}}x", "[1, t ~ 'x', {a: 1}], ".repeat(n)),
                _ => format!("{{% macro m(a) %}}{{% if a %}}{{{{ [a, a]|length }}}}{{% endif %}}{{% endmacro %}}{{% for i in 1..{n} %}}{{% set z = _self.m(i) %}}{{% endfor %}}x"),
            };
            let env = environment(vec![("index".into(), code)], false);
            let mut c = Array::new();
            c.insert("t", true);
            match env.render("index", c) {
                Ok(o) => ok(o == "x", o),
                Err(e) => limit(e.to_string()),
            }
        }
        "h_errmix" | "h_errmixdbg" => {
            let mut e = twig::Error::runtime("first");
            for _ in 0..n {
                e = twig::Error::runtime("next").with_previous(PhpError::error("php").with_previous(PhpError::error("x")));
                let outer = twig::Error::runtime("outer").with_previous(e);
                e = outer;
            }
            let s = if kind == "h_errmix" { e.to_string() } else { format!("{e:#?}") };
            ok(!s.is_empty(), s.len().to_string())
        }
        "h_iterchain" => {
            let v = fold(n, aggregate(Value::Int(1)), |child| {
                ObjectBuilder::new("Chain")
                    .iterable(|_, _| Ok(Array::new()))
                    .method("getIterator", [], move |_, _, _| Ok(child.clone()))
                    .build()
                    .into()
            });
            let env = environment(vec![("index".into(), "{% for x in v %}{{ x }}{% endfor %}".into())], false);
            let mut c = Array::new();
            c.insert("v", v);
            match env.render("index", c) {
                Ok(o) => ok(o == "1", o),
                Err(e) => limit(e.to_string()),
            }
        }
        _ => None,
    }
}

/// `r`: how many macro calls are around the expression of a value kind (or the code of a syntax kind, compiled there).
pub fn run(kind: &str, n: usize, r: usize, every: bool) -> Outcome {
    if let Some(result) = host(kind, n) {
        return result;
    }
    let mut case = if let Some((code, expected)) = syntax(kind, n) {
        let templates = if r == 0 {
            vec![("index".to_string(), code)]
        } else {
            vec![
                ("deep".to_string(), code),
                (
                    "index".to_string(),
                    format!("{{% macro r(n, v) %}}{{% if n > 1 %}}{{{{ _self.r(n - 1, v) }}}}{{% else %}}{{{{ include('deep', v) }}}}{{% endif %}}{{% endmacro %}}{{{{ _self.r({r}, _context) }}}}"),
                ),
            ]
        };
        Case { templates, expected: Some(expected) }
    } else if let Some(case) = calls(kind, n) {
        case
    } else if let Some((code, expected)) = values(kind, n) {
        let code = if r == 0 {
            code
        } else {
            format!("{{% macro r(n, {ALL}) %}}{{% if n > 1 %}}{{{{ _self.r(n - 1, {ALL}) }}}}{{% else %}}{code}{{% endif %}}{{% endmacro %}}{{{{ _self.r({r}, {ALL}) }}}}")
        };
        Case { templates: vec![("index".into(), code)], expected: expected.map(Into::into) }
    } else {
        panic!("unknown kind {kind}")
    };
    case.templates.push(("base".into(), "{% block b %}{% endblock %}".into()));
    case.templates.push(("echo".into(), "{{ x }}".into()));
    case.templates.push((
        "index2".into(),
        "{% macro r(n) %}{% if n > 0 %}{{ include(template_from_string('{% import \"index2\" as i %}{{ i.r(n) }}'), {n: n - 1})|raw }}{% else %}.{% endif %}{% endmacro %}".into(),
    ));
    let env = environment(case.templates, every);
    env.add_function(TwigFunction::from_fn("callit", ["f".into(), "h".into(), "n".into()], |call, args| {
        call.invoke(&args[0], vec![args[1].clone(), args[2].clone()])
    }))
    .unwrap();
    let mut c = Array::new();
    c.insert("t", true);
    c.insert("f", false);
    c.insert("i", Value::Array(Array::from_values([Value::Int(0)])));
    let object: Value = ObjectBuilder::new("Obj")
        .property("id", 7)
        .method("me", [], |this, _, _| Ok(Value::Object(this.clone())))
        .method("echo", [Param::required("x")], |_, args, _| Ok(args.get(0).cloned().unwrap_or(Value::Null)))
        .build()
        .into();
    c.insert("o", object);
    let dumpall = kind == "dumpall";
    let want = |names: &[&str]| VALUES.contains(&kind) && (names.contains(&kind) || dumpall);
    let m = |b: bool| if b { n } else { 0 };
    c.insert("a", nested(m(VALUES.contains(&kind))));
    c.insert("b", nested(m(VALUES.contains(&kind))));
    c.insert("s", fold(m(want(&["string", "stringconcat", "joinnest"])), Value::from("leaf"), stringable));
    c.insert("sc", fold(m(want(&["stringconv"])), Value::from("leaf"), converting));
    c.insert("g", fold(m(want(&["agglen", "aggjoin", "aggprint"])), Value::Int(1), aggregate));
    c.insert("it", fold(m(want(&["iterables"])), Value::Int(1), iterable));
    c.insert("p", fold(m(want(&["dumpobj", "objeq", "objcmp"])), Value::Int(1), node));
    c.insert("q", fold(m(want(&["dumpobj", "objeq", "objcmp"])), Value::Int(1), node));
    c.insert("pm", fold(m(want(&["dumpmix", "urlmix", "objarreq", "tojsonobj"])), Value::Int(1), node_in_array));
    c.insert("qm", fold(m(want(&["dumpmix", "urlmix", "objarreq", "tojsonobj"])), Value::Int(1), node_in_array));
    c.insert("c", aggregate(Value::Int(1)));
    c.insert("big", Value::Array(Array::from_values((0..500).map(Value::Int))));
    let d = n.min(20);
    let rx = match kind {
        "regexu" => format!("/{}a{}/", "(?:".repeat(d), "|[é\\w])*".repeat(d)),
        _ => format!("/{}a{}/", "(b|".repeat(d), "d)*".repeat(d)),
    };
    c.insert("rx", rx.as_str());
    c.insert("deepcode", format!("{}1{}", "{% if 1 %}".repeat(n), "{% endif %}".repeat(n)).as_str());
    let result = env.render("index", c);
    drop(env);
    match result {
        Ok(o) => {
            let right = case.expected.as_ref().is_none_or(|e| *e == o || e.trim() == o.trim());
            (if right { 0 } else { 5 }, format!("{}: {}", o.len(), o.chars().take(60).collect::<String>()))
        }
        Err(e) => {
            let e = e.to_string();
            (if is_limit(&e) { 3 } else { 4 }, e)
        }
    }
}
