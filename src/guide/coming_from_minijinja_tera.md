Coming from minijinja or Tera: how Twig's syntax differs from Jinja's, and the API next to theirs.

# Why twig-rs, and why not

Choose twig-rs when you have Twig templates (from a PHP or Symfony project, or designers who know Twig), when you
need output identical to PHP's during a migration, or when untrusted users write templates and you want Twig's
sandbox with an allow-list policy. Choose another engine when your templates are Jinja already, when build time and
binary size matter most (twig-rs compiles PCRE2 from C and links date and Unicode tables: about 7.5 MB for a release
hello world), or when you want templates checked at compile time (Askama).

# The syntax

Twig and Jinja look alike, and most of a Jinja template reads as Twig. The differences that matter first:

| | Jinja (minijinja, Tera) | Twig |
|---|---|---|
| concatenation | `~` (also `+` for strings in some engines) | `~` only; `+` is numeric |
| tests | `x is defined`, `x is divisibleby(3)` | `x is defined`, `x is divisible by(3)` |
| methods of values | `items.items()`, `name.upper()` (minijinja) | none: filters only (`items\|keys`, `name\|upper`) |
| loop helpers | `loop.cycle('a', 'b')` | `cycle(['a', 'b'], loop.index0)` |
| macros | `{% macro %}`, called directly in the same file | `{% import "forms.html" as forms %}` then `forms.input()`; `_self` for the same file |
| filter block | `{% filter upper %}` | `{% apply upper %}` |
| defaults | `x \| default('y')` | `x\|default('y')`, `x ?? 'y'`, `x ?: 'y'` |
| ternary | `a if cond else b` | `cond ? a : b` |
| whitespace | `{%- -%}` | `{%- -%}` and `{%~ ~%}` (keep newlines) |
| includes | `{% include "x" %}` | `{% include "x" with {a: 1} only %}`, `include()`, `{% embed %}` |

The [Twig documentation](https://twig.symfony.com/doc/3.x/templates.html) is the reference; twig-rs follows it
exactly.

```
use twig::{ArrayLoader, Environment, context};

let env = Environment::new(ArrayLoader::new([(
    "index",
    "{% macro badge(text) %}<b>{{ text|upper }}</b>{% endmacro %}\
     {% for user in users %}{{ _self.badge(user.name ~ '!') }}{{ loop.last ? '' : ', ' }}{% endfor %} \
     {{ missing ?? 'none' }} {{ 9 is divisible by(3) ? 'yes' }} \
     {% apply lower %}TITLE{% endapply %}",
)]));
let users = [context! { name => "ann" }, context! { name => "bob" }];
assert_eq!(env.render("index", context! { users })?, "<b>ANN!</b>, <b>BOB!</b> none yes title");
# Ok::<(), twig::Error>(())
```

Semantics differ too:

- **Undefined variables.** Twig's default prints nothing for a missing variable or attribute (as minijinja's
  default does); `strict_variables: true` makes it an error (as Tera does).
- **Autoescaping.** On for every template, with the `html` strategy, whatever the file extension; minijinja and Tera
  choose by extension. `autoescape: "name"` chooses by extension Twig's way, and Twig also has the `js`, `css`,
  `url` and `html_attr` strategies ([autoescaping](crate::guide::autoescaping)).
- **Values are PHP values.** Integers and floats print as PHP prints them (`1.0` prints `1`), string keys such as
  `"1"` become integers, and comparisons follow PHP 8 (`"abc" == 0` is false).

# The API

| minijinja / Tera | twig-rs |
|---|---|
| `Environment::new()` + `env.add_template("x", src)` / `Tera::new("templates/**/*")` | `Environment::new(ArrayLoader::new([("x", src)]))` / `Environment::new(FilesystemLoader::new(["templates"])?)` |
| `env.get_template("x")?.render(ctx)` / `tera.render("x", &ctx)` | `env.render("x", ctx)?` (or `env.load("x")?.render(ctx)?`) |
| `context! { name => "x" }` (minijinja) / `Context::new()` + `insert` (Tera) | `context! { name => "x" }`; any map or array of pairs is a context too |
| `Value::from_serialize(&s)` / `Context::from_serialize(&s)` | `twig::to_value(&s)?` / `twig::to_context(&s)?` (feature `serde`, on by default) |
| `env.add_filter("shout", \|s: String\| ...)` | `env.add_filter(TwigFilter::typed("shout", \|s: String\| ...))?` |
| `env.add_function(...)`, `env.add_test(...)` | `env.add_function(TwigFunction::typed(...))?`, `env.add_test(TwigTest::typed(...))?` |
| `env.set_auto_reload(true)` (minijinja) | `EnvironmentOptions { auto_reload: Some(true), .. }` (on with `debug`) |
| `err` with `{err:#}` for a report | `{err}` is Twig's message, `{err:#}` and `{err:?}` the report with the source lines |
| `Environment<'static>` in an `Arc` | `Environment` is a cheap `Clone + Send + Sync` handle already |

One difference in style: an environment is configured (filters, functions, extensions, globals) before its first
template is loaded, and refuses changes afterwards, as Twig does.

```
use twig::prelude::*;

let env = Environment::new(ArrayLoader::new([("index", "{{ name|shout }}")]));
env.add_filter(TwigFilter::typed("shout", |s: String| s.to_uppercase() + "!"))?;
assert_eq!(env.render("index", context! { name => "twig" })?, "TWIG!");
// too late now
assert!(env.add_filter(TwigFilter::typed("whisper", |s: String| s.to_lowercase())).is_err());
# Ok::<(), twig::Error>(())
```
