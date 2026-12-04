# Twig template engine for Rust

twig-rs renders [Twig](https://twig.symfony.com/) templates exactly like **Twig 3.31.1 on PHP 8.5.13**: the same
output bytes, error messages, autoescaping and sandbox, so templates from PHP projects work unchanged. Data, filters,
functions, loaders and security policies are written in Rust; no PHP is involved. See [Compatibility](#compatibility)
for what "exactly" covers.

## Installation

Nothing is published on crates.io yet. Until 0.2.0 is, depend on the repository:

```toml
[dependencies]
twig = { git = "https://github.com/Nercury/twig-rs" }
```

- Needs Rust 1.88 or newer and a C compiler (PCRE2, behind the `matches` operator, is built from PHP's bundled
  sources).
- The first debug build takes about a minute and a half (measured on a 24-thread machine).
- A release hello world is about 7.5 MB, mostly date, Unicode and charset tables and PCRE2.
- The `serde` feature is on by default; `default-features = false` leaves it out.

## A first template

```rust
use twig::prelude::*;

fn main() -> twig::Result<()> {
    let env = Environment::new(ArrayLoader::new([("hello", "Hello {{ name }}!")]));
    println!("{}", env.render("hello", context! { name => "<world>" })?); // Hello &lt;world&gt;!
    Ok(())
}
```

## Templates on disk

```rust,no_run
use twig::prelude::*;

fn main() -> twig::Result<()> {
    // templates/base.html.twig, templates/page.html.twig, @admin/... in templates/admin/
    let loader = FilesystemLoader::new(["templates"])?;
    loader.add_path("templates/admin", "admin")?;
    let env = Environment::with_options(
        loader,
        // in debug builds, edited templates are compiled again on the next render
        EnvironmentOptions { debug: cfg!(debug_assertions), ..Default::default() },
    );
    print!("{}", env.render("page.html.twig", context! { title => "News" })?);
    Ok(())
}
```

## Data from Rust structs

```rust
use serde::Serialize;
use twig::prelude::*;

#[derive(Serialize)]
struct Page {
    title: String,
    posts: Vec<Post>,
}

#[derive(Serialize)]
struct Post {
    title: String,
    tags: Vec<String>,
}

fn main() -> twig::Result<()> {
    let env = Environment::new(ArrayLoader::new([(
        "blog",
        "<h1>{{ title }}</h1>{% for post in posts %}<h2>{{ post.title }}</h2>{{ post.tags|join(', ') }}{% endfor %}",
    )]));
    let page = Page {
        title: "Blog".into(),
        posts: vec![Post { title: "Twig in Rust".into(), tags: vec!["rust".into(), "twig".into()] }],
    };
    // the struct's fields are the template's variables
    let html = env.render("blog", twig::to_context(&page)?)?;
    assert_eq!(html, "<h1>Blog</h1><h2>Twig in Rust</h2>rust, twig");
    Ok(())
}
```

## Objects and filters

Templates call methods on Rust objects as they would on PHP objects. Filters, functions and tests are Rust closures
with typed parameters:

```rust
use twig::prelude::*;

fn main() -> twig::Result<()> {
    let env = Environment::new(ArrayLoader::new([(
        "index",
        "{{ user.name|shout }}{{ user.admin ? ' (admin)' }}",
    )]));
    env.add_filter(TwigFilter::typed("shout", |s: String| s.to_uppercase() + "!"))?;
    let user = ObjectBuilder::new("App\\User")
        .property("name", "Fabien")
        // `user.admin` calls `isAdmin()`, as in Twig
        .method("isAdmin", [], |_, _, _| Ok(true))
        .build();
    assert_eq!(env.render("index", context! { user })?, "FABIEN! (admin)");
    Ok(())
}
```

## Errors

`{}` prints Twig's message, byte for byte. `{:#}` and `{:?}` (what `fn main() -> twig::Result<()>` and `unwrap()`
print) add the template lines around the error:

```rust
use twig::prelude::*;

fn main() {
    let env = Environment::new(ArrayLoader::new([(
        "index.html",
        "<ul>\n{% for item in items %}\n  <li>{{ item|upper }</li>\n{% endfor %}\n</ul>",
    )]));
    let error = env.render("index.html", context! {}).unwrap_err();
    assert_eq!(error.to_string(), "Unexpected \"}\" in \"index.html\" at line 3 column 21.");
    assert_eq!(
        format!("{error:#}"),
        r#"Twig\Error\SyntaxError: Unexpected "}" in "index.html" at line 3 column 21.
 --> index.html:3:21
  |
1 | <ul>
2 | {% for item in items %}
3 >   <li>{{ item|upper }</li>
  |                     ^
4 | {% endfor %}
5 | </ul>"#
    );
}
```

## Learn more

- **Template syntax**: Twig's own documentation applies as is:
  [Twig for Template Designers](https://twig.symfony.com/doc/3.x/templates.html),
  [tags](https://twig.symfony.com/doc/3.x/tags/index.html),
  [filters](https://twig.symfony.com/doc/3.x/filters/index.html),
  [functions](https://twig.symfony.com/doc/3.x/functions/index.html),
  [tests](https://twig.symfony.com/doc/3.x/tests/index.html).
- **The guide**: the `twig::guide` module of the API docs (`cargo doc --open`), one tested page per topic: quick
  start, template data, loaders and reloading, errors, Rust objects, autoescaping, extending Twig, the sandbox,
  threads. Source: [`src/guide/`](src/guide/).
- **Examples**: [`examples/`](examples/README.md), indexed by task (`cargo run --example hello`); web framework
  integrations in [`examples-web/`](examples-web/README.md).
- **Migrating**: [from PHP Twig](src/guide/coming_from_php_twig.md),
  [from minijinja or Tera](src/guide/coming_from_minijinja_tera.md).
- **What is included**: all of Twig's core, nothing more. Symfony's `path()`, `asset()`, `|trans`, `form_*()` and
  the Twig Extra filters are not part of Twig; [what is included](src/guide/whats_included.md) shows how to add
  simple versions.
- **Editors**: Twig's editor plugins, language servers and formatters work unchanged
  ([editor tooling](src/guide/editor_tooling.md)).
- **Changes**: [`CHANGELOG.md`](CHANGELOG.md).

## Compatibility

| Component | Version |
|---|---|
| Twig | 3.31.1 |
| PHP | 8.5.13, 64-bit, built-in ini defaults (`precision=14`, `serialize_precision=-1`, `date.timezone=UTC`) |
| PCRE2 (`matches`) | 10.44, as bundled with PHP |
| timelib, timezonedb (dates) | 2022.17, 2026.6 |
| Unicode (mbstring case mapping) | 17.0 |
| iconv (`convert_encoding`, escaping charsets) | glibc 2.41 (see [Charsets](#charsets-and-the-glibc-iconv-feature)) |

"The same" means output bytes, error classes and messages with template names and lines, and PHP warnings and
deprecations. All 500 runnable cases of Twig 3.31.1's integration fixtures pass, and Twig's behaviour-level PHPUnit
tests are ported. What deliberately or necessarily differs (PHP-internal file names in messages, object handle
numbers, unseeded randomness, recursion limits, unsupported charsets, host APIs with no PHP equivalent) is listed in
[`reference/deviations.md`](reference/deviations.md); any other difference is a bug. Pinned versions and the oracle
image: [`reference/target.md`](reference/target.md).

### Charsets and the `glibc-iconv` feature

By default, charset conversion (the `convert_encoding` filter, escaping with a non-UTF-8 `charset`) matches PHP's
`iconv()` on glibc for 1,093 of glibc's 1,180 charset names: the UTF and UCS charsets, ASCII, ISO-8859-1, 218 other
single-byte charsets, the CJK multi-byte charsets and ISO-2022-JP, -JP-2 and -KR. The rest (ISO-2022-CN, UTF-7,
JIS X 0213, the EBCDIC double-byte codepages, ...) fail with
`iconv(): conversion of charset "X" is not supported by twig-rs`. The `glibc-iconv` feature adds them through the
`twig-iconv` crate:

```toml
twig = { git = "https://github.com/Nercury/twig-rs", features = ["glibc-iconv"] }
```

**`twig-iconv` is licensed under the GNU LGPL 2.1 or later**, because it follows glibc's sources. A program built
with the feature contains LGPL code and must meet the LGPL's conditions when distributed. Without the feature, no
LGPL code is compiled in. A converter can also be set per environment with `EnvironmentOptions::iconv_backend`.

## Performance

Measured on 2026-11-27 against PHP Twig with identical output
([`research/benchmarks/README.md`](research/benchmarks/README.md), scenarios in [`benches/`](benches/README.md)):

- Compiling templates: 10.3 to 11.8 times faster.
- Rendering with warm caches: escaping 4.7 times faster, inheritance 2.1, loops, macros and dates 1.2 to 1.5;
  filters 1.02 times slower. Against PHP with OPcache and the tracing JIT: 1.1 to 4.1 times faster, filters 1.21
  times slower.

twig-rs does not set a global allocator. On Windows, hosts that render a lot benefit from a fast one such as
`mimalloc`.

## Layout

| Path | Contents |
|---|---|
| `src/` (crate `twig`) | lexer, parser, node visitors, code generator, VM, runtime, extensions, loaders |
| `crates/twig-value` | PHP 8.5 value model, operators, conversions and the PHP builtins Twig calls |
| `crates/twig-iconv` | (optional, LGPL) glibc's `iconv()`, behind the `glibc-iconv` feature |
| `crates/twig-unicode` | Unicode 17.0 tables and mbstring-compatible case mapping |
| `crates/twig-pcre` | PCRE2 10.44 with PHP's `preg_match()` semantics |
| `crates/twig-timelib`, `crates/twig-date` | timelib port with timezonedb 2026.6, PHP's `DateTime` family |
| `crates/twig-test-support` | (development only) Twig's integration fixtures, PHP test classes |
| `crates/twig-fuzz` | (development only) differential testing against PHP |
| `tests/` | the fixture suite, ported PHPUnit tests, oracle-generated and fuzz regression vectors |
| `benches/` | criterion benchmarks |
| `plans/`, `reference/`, `research/` | open work, facts about the target, investigations |

## Contributing

PHP decides what is correct. [`research/php-oracle`](research/php-oracle/README.md) runs Twig 3.31.1 on PHP 8.5.13
in Docker and answers JSON batches (render templates, evaluate PHP, run an upstream fixture). To change template
behaviour:

1. Reproduce the difference with [`twig-fuzz`](crates/twig-fuzz/src/lib.rs) (`cargo run -p twig-fuzz -- help`):
   `oracle` runs cases through PHP, `diff` compares them with twig-rs, `drive` does both and minimises the
   mismatches, `generate` writes random cases.
2. Port the fix from the upstream sources (Twig 3.31.1, php-src 8.5.13), keeping their algorithm and messages and
   citing them in doc comments ([`reference/conventions.md`](reference/conventions.md)).
3. Pin the behaviour with oracle-generated vectors, in `tests/vectors/fuzz/`
   ([rules](tests/vectors/fuzz/README.md)) or next to the tests.
4. Run the local checks in [`reference/conventions.md`](reference/conventions.md): formatting, clippy, tests with
   and without `--all-features`, docs, the MSRV build, `cargo deny check`. There is no hosted CI. The tests do not
   need Docker.

Open work: [`plans/`](plans/roadmap.md).

## Licence

twig-rs is BSD-3-Clause ([`LICENSE`](LICENSE)). It contains code ported from Twig (BSD-3-Clause), PHP (PHP License
3.01), the Zend Engine (Zend Engine License 2.00) and other third-party sources listed in [`NOTICE`](NOTICE), so
each crate's `license` field combines the licences of what it contains:

| Crate | Licence |
|---|---|
| `twig` | `BSD-3-Clause AND PHP-3.01 AND Zend-2.0 AND MIT` |
| `twig-value` | `BSD-3-Clause AND PHP-3.01 AND Zend-2.0 AND MIT AND ISC AND Zlib AND Apache-1.0 AND dtoa AND Unicode-3.0` |
| `twig-unicode` | `BSD-3-Clause AND PHP-3.01 AND Unicode-3.0 AND MIT` |
| `twig-pcre` | `BSD-3-Clause AND BSD-2-Clause AND PHP-3.01` |
| `twig-timelib` | `MIT` |
| `twig-date` | `BSD-3-Clause AND PHP-3.01 AND Zend-2.0` |
| `twig-iconv` (optional) | `LGPL-2.1-or-later AND PHP-3.01 AND Unicode-3.0` ([`LICENSE`](crates/twig-iconv/LICENSE)) |

Only `twig-iconv`, enabled by the `glibc-iconv` feature, is LGPL; see [above](#charsets-and-the-glibc-iconv-feature).
