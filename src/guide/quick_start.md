Quick start: environments, options, rendering, and the settings for development.

# Installing

twig-rs is not on crates.io yet. Until version 0.2.0 is published, depend on the repository:

```toml
[dependencies]
twig = { git = "https://github.com/Nercury/twig-rs" }
```

Building needs Rust 1.88 or newer and a C compiler (PCRE2, the regular expression library of the `matches`
operator, is compiled from the sources PHP bundles). The first build compiles PCRE2 and the date and Unicode tables
and takes a minute or two; a hello-world binary in release mode is about 7.5 MB, mostly those tables. The `serde`
feature is on by default (see [data]).

# Environments

An [`Environment`] holds the options, the extensions and globals, a [loader] that finds template sources by
name, and the templates it compiled. Create one per configuration and keep it: each template is lexed,
parsed and compiled once per environment (in memory: Twig's `cache` option has no equivalent), then rendered as
often as needed. [`EnvironmentOptions`] are Twig's options with Twig's defaults.

```
use twig::{ArrayLoader, Environment, EnvironmentOptions, context};

let loader = ArrayLoader::new([
    ("base.html", "<title>{% block title %}{% endblock %}</title>{% block body %}{% endblock %}"),
    (
        "news.html",
        "{% extends 'base.html' %}{% block title %}{{ title }}{% endblock %}\
         {% block body %}{% for item in items %}<p>{{ item }}</p>{% endfor %}{% endblock %}",
    ),
]);
let options = EnvironmentOptions { strict_variables: true, ..Default::default() };
let env = Environment::with_options(loader, options);

let html = env.render("news.html", context! { title => "News", items => ["a", "b"] })?;
assert_eq!(html, "<title>News</title><p>a</p><p>b</p>");

// A loaded template renders without asking the loader again, also one block at a time.
let news = env.load("news.html")?;
assert_eq!(news.render_block("title", context! { title => "Draft" })?, "Draft");
# Ok::<(), twig::Error>(())
```

Real applications keep their templates in files: a [`FilesystemLoader`] reads them from directories (see
[loaders_and_reload], which also covers templates compiled into the binary).

# Rendering

[`render`](crate::Environment::render) returns a `String`. Twig's output is a byte string, though:
[`render_bytes`](crate::Environment::render_bytes) returns the bytes (a template may print bytes that are not UTF-8),
and [`display`](crate::Environment::display) writes them to a [`Sink`](crate::vm::Sink) as they are produced: any
[`std::io::Write`] (a `Vec<u8>`, a file, a socket, a locked stdout).
[`render_string`](crate::Environment::render_string) renders template source that no loader knows, and
[`create_template`](crate::Environment::create_template) compiles it into a template to render several times (Twig's
`createTemplate()`).

```
use twig::{Array, context};
# let env = twig::Environment::new(twig::ArrayLoader::new([("index", "")]));

assert_eq!(env.render_string("Hello {{ name }}!", context! { name => "you" })?, "Hello you!");

let template = env.create_template(b"{% for i in 1..3 %}{{ i }}{% endfor %}", None)?;
// a file, a socket, a locked stdout, ...
let mut writer = std::io::Cursor::new(Vec::new());
template.display(Array::new(), &mut writer)?;
assert_eq!(writer.into_inner(), b"123");
# Ok::<(), twig::Error>(())
```

# Settings for development

Twig's defaults suit production. In development, as Symfony does in debug mode, turn on:

- `debug`: templates keep their source for error messages, `dump()` prints (with [`DebugExtension`], see
  [whats_included]), and `auto_reload` follows it, so templates edited on disk are compiled again on the next
  render ([reloading templates](crate::guide::loaders_and_reload#reloading-templates));
- `strict_variables`: a missing variable or attribute is an error instead of an empty string;
- a [`DiagnosticsPolicy`](crate::runtime::DiagnosticsPolicy) that does not ignore PHP's warnings (`Array to string
  conversion`, deprecations), see [errors].

```
use twig::runtime::DiagnosticsPolicy;
use twig::{ArrayLoader, DebugExtension, Environment, EnvironmentOptions, context};

let dev = cfg!(debug_assertions);
let env = Environment::with_options(
    ArrayLoader::new([("index", "{{ user.nmae }}")]),
    EnvironmentOptions { debug: dev, strict_variables: dev, ..Default::default() },
);
if dev {
    env.add_extension(DebugExtension::new())?;
    env.set_diagnostics_policy(DiagnosticsPolicy::Error);
}

let result = env.render("index", context! { user => context! { name => "Fabien" } });
if dev {
    assert_eq!(
        result.unwrap_err().to_string(),
        "Key \"nmae\" for sequence/mapping with keys \"name\" does not exist in \"index\" at line 1.",
    );
}
# Ok::<(), twig::Error>(())
```

An error printed with `{:#}` or `{:?}` (what `fn main() -> twig::Result<()>` and `unwrap()` print) shows the template
lines around the failure; [errors] has the details.

[`DebugExtension`]: crate::DebugExtension
[`EnvironmentOptions`]: crate::EnvironmentOptions
[`Environment`]: crate::Environment
[`FilesystemLoader`]: crate::FilesystemLoader
[`std::io::Write`]: std::io::Write
[data]: crate::guide::data
[errors]: crate::guide::errors
[loader]: crate::loader
[loaders_and_reload]: crate::guide::loaders_and_reload
[whats_included]: crate::guide::whats_included
