Template data: contexts, the `context!` macro, conversions of Rust data, serde, globals.

# Contexts

A template's context is a PHP array: an [`Array`] (ordered, with PHP's key rules) of [`Value`]s (`null`, bool,
int, float, byte string, array, object). Rust data converts with `From`:

- scalars and strings: `bool`, the integer types, `f32` and `f64`, `char`, `&str`, `String`, `Cow<str>`; byte
  strings: `&[u8]`, `Vec<u8>`, [`PhpString`]; `Option<T>`, where `None` is `null`;
- lists: `Vec<T>`, `&[T]`, `[T; N]`;
- arrays with keys: `HashMap`, `BTreeMap`, `IndexMap` and `[(K, V); N]`, with PHP's key normalisation (`"1"`
  becomes the integer key `1`).

Integers beyond PHP's `int` range become floats, as `json_decode()` makes them; [`value::value`] has the whole
table. The [`context!`] macro builds an `Array` of `key => value` entries, and contexts nest. The render methods
take anything that converts into an `Array`, so a map or an array of pairs is a context as it is:

```
use std::collections::BTreeMap;
use twig::{ArrayLoader, Environment, context};

let env = Environment::new(ArrayLoader::new([
    (
        "index",
        "{{ user.name }} ({{ user.roles|join(', ') }}): \
         {% for key, score in scores %}{{ key }}={{ score }} {% endfor %}{{ next ?? 'none' }}",
    ),
    ("pair", "{{ a }} and {{ b }}"),
]));
let scores = BTreeMap::from([("a", 1.5), ("b", 2.0)]);
let context = context! {
    user => context! { name => "Fabien", roles => ["admin", "dev"] },
    scores, // shorthand for `scores => scores`
    next => None::<String>,
};
assert_eq!(env.render("index", context)?, "Fabien (admin, dev): a=1.5 b=2 none");
assert_eq!(env.render("pair", BTreeMap::from([("a", 1), ("b", 2)]))?, "1 and 2");
assert_eq!(env.render("pair", [("a", "x"), ("b", "y")])?, "x and y");
# Ok::<(), twig::Error>(())
```

An [`Array`] implements `FromIterator` and `Extend` for `(key, value)` pairs, each pair
written as `$array[$key] = $value` (PHP's key normalisation, the last write wins), so data of the request
merges into the data of a page without a loop:

```
use twig::{ArrayLoader, Environment, context};

let env = Environment::new(ArrayLoader::new([("page", "{{ title }} for {{ user }} at {{ path }}")]));
let request = context! { user => "fabien", path => "/news" };
let mut page = context! { title => "News", user => "guest" };
page.extend(request);
assert_eq!(env.render("page", page)?, "News for fabien at /news");
# Ok::<(), twig::Error>(())
```

# Structs: serde

With the `serde` feature (on by default), `twig::to_context` makes a context of anything that implements serde's
`Serialize` and serializes to a struct or a map (its fields become the variables), and `twig::to_value` makes a
single value: structs and maps become arrays, sequences lists, `None` and unit `null`, and enums follow serde_json's external
tagging (the `serde` module of [`value`](crate::value) has the mapping).

```
# #[cfg(feature = "serde")]
# fn main() -> twig::Result<()> {
#[derive(serde::Serialize)]
struct Page {
    title: &'static str,
    tags: Vec<&'static str>,
    author: Option<&'static str>,
}

let env = twig::Environment::new(twig::ArrayLoader::new([(
    "page",
    "{{ title }}: {{ tags|join(', ') }} by {{ author ?? 'nobody' }}",
)]));
let page = Page { title: "News", tags: vec!["a", "b"], author: None };
assert_eq!(env.render("page", twig::to_context(&page)?)?, "News: a, b by nobody");
# Ok(())
# }
# #[cfg(not(feature = "serde"))]
# fn main() {}
```

A program built with `default-features = false` has no serde; its data is made with `context!`, `From` and
[objects](crate::guide::objects).

# Globals

Globals are variables every template sees: [`Environment::add_global`] adds one (until the first template is
loaded; afterwards only existing globals change), an extension's [`globals`](crate::extension::Extension::globals)
several. HTML that must not be escaped again is passed as [`Markup`] ([`Markup::html`], see
[autoescaping](crate::guide::autoescaping)). Objects with methods are the next page,
[objects](crate::guide::objects).

[`Array`]: crate::Array
[`Environment::add_global`]: crate::Environment::add_global
[`Markup::html`]: crate::Markup::html
[`Markup`]: crate::Markup
[`PhpString`]: crate::PhpString
[`Value`]: crate::Value
[`context!`]: crate::context!
[`value::value`]: crate::value::value
