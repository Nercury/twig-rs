# Twig template engine for Rust

twig-rs renders [Twig](https://twig.symfony.com/) templates exactly like **Twig 3.31.1 on PHP 8.5.13** renders them:
the same output bytes, the same error messages, the same autoescaping and sandbox, so templates work copy-pasted
from PHP projects. Data, filters, functions, loaders and security policies are Rust; there is no PHP interpreter
involved. ([What "exactly" covers](#compatibility).)

## Installation

twig-rs is not on crates.io yet. Until version 0.2.0 is published, depend on the repository:

```toml
[dependencies]
twig = { git = "https://github.com/Nercury/twig-rs" }
```

Building needs Rust 1.88 or newer and a C compiler: PCRE2, the regular expression library of Twig's `matches`
operator, is compiled from the sources PHP bundles. The first build takes about a minute and a half (debug, measured
on a 24-thread machine), and a release hello world is about 7.5 MB, mostly date, Unicode and charset tables and
PCRE2. The `serde` feature is on by default (`default-features = false` leaves serde out).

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

## Learn more

- **The template language** is Twig's, so Twig's documentation is twig-rs's syntax reference, as it is:
  [Twig for Template Designers](https://twig.symfony.com/doc/3.x/templates.html) and the
  [tags](https://twig.symfony.com/doc/3.x/tags/index.html),
  [filters](https://twig.symfony.com/doc/3.x/filters/index.html),
  [functions](https://twig.symfony.com/doc/3.x/functions/index.html) and
  [tests](https://twig.symfony.com/doc/3.x/tests/index.html).
- **The guide** is the `twig::guide` module of the crate documentation (`cargo doc --open`; on docs.rs once
  published), one page per topic with tested examples: quick start, template data, loaders and reloading, errors,
  Rust types as objects, autoescaping, extending Twig, the sandbox, threads. Its pages are Markdown files in
  [`src/guide/`](src/guide/).
- **Migrating**: [coming from PHP Twig](src/guide/coming_from_php_twig.md),
  [coming from minijinja or Tera](src/guide/coming_from_minijinja_tera.md).
- **What is included**: Twig's core, exactly. Symfony's `path()`, `asset()`, `|trans`, `form_*()` and the Twig Extra
  filters are not Twig's and are not included; [what is included](src/guide/whats_included.md) shows how to add
  simple versions. Deliberate differences from PHP are listed in [`reference/deviations.md`](reference/deviations.md).
- **Examples**: [`examples/`](examples/README.md) (`cargo run --example hello`) and web framework integrations in
  [`examples-web/`](examples-web/README.md).
- **Editors**: Twig's editor plugins, language servers and formatters work as they are
  ([editor tooling](src/guide/editor_tooling.md)).

## Errors

`{}` of an error is Twig's message, byte for byte. `{:#}` and `{:?}`, which `fn main() -> twig::Result<()>` and
`unwrap()` print, add the template lines around the error:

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

## Objects and filters

Templates call the methods of Rust objects like those of PHP objects, and filters, functions and tests are Rust
closures with typed parameters:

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

## Status

- The engine is complete: the lexer, the parser with the whole expression grammar and every core tag, the node
  visitors (correctness checks, auto-escaping with every strategy, the optimizer, the sandbox), a compiler to a
  low-level instruction set and a virtual machine with PHP's value semantics, every core filter, function and test,
  dates (a port of PHP's timelib), the `matches` operator (PCRE2 as PHP bundles it), the sandbox, the debug and
  string-loader extensions, and the array, filesystem and chain loaders.
- All 500 runnable cases of Twig 3.31.1's integration fixtures pass (two more are skipped by their `--CONDITION--`,
  as in PHPUnit), and Twig's behaviour-level PHPUnit tests are ported.
- Differential fuzzing against PHP ran six rounds; the last, 360,000 generated templates across 12 construct families,
  found nothing new ([`research/fuzzing.md`](research/fuzzing.md)). Deliberate differences are listed in
  [`reference/deviations.md`](reference/deviations.md).
- The API is being prepared for a first release ([`plans/product.md`](plans/product.md)); nothing is published on
  crates.io yet. Once 0.2.0 is published, the dependency becomes `twig = "0.2"`. Changes between versions are listed
  in [`CHANGELOG.md`](CHANGELOG.md).

## Compatibility

| Component | Version |
|---|---|
| Twig | 3.31.1 |
| PHP | 8.5.13, 64-bit, PHP's built-in ini defaults (`precision=14`, `serialize_precision=-1`, `date.timezone=UTC`) |
| PCRE2 (`matches`) | 10.44, as bundled with PHP |
| timelib, timezonedb (dates) | 2022.17, 2026.6 |
| Unicode (mbstring case mapping) | 17.0 |
| iconv (`convert_encoding`, escaping charsets) | glibc 2.41: the Unicode charsets, the single-byte charsets, the CJK multi-byte charsets and ISO-2022-JP, -JP-2 and -KR by default; with the `glibc-iconv` feature nearly every charset glibc converts |

"The same" covers output bytes, error classes and messages with template names and lines, PHP warnings and
deprecations. What cannot or deliberately does not match (PHP-internal file names in messages, object handle numbers,
unseeded randomness, recursion limits, charsets not converted yet, host APIs without a PHP equivalent) is listed in
[`reference/deviations.md`](reference/deviations.md); anything else that differs is a bug. The pinned versions and
the oracle image are in [`reference/target.md`](reference/target.md).

### Charsets and the `glibc-iconv` feature

By default twig-rs converts charsets (the `convert_encoding` filter, escaping with a `charset` other than UTF-8)
exactly like PHP's `iconv()` on glibc for UTF-8, UTF-16, UTF-32, UCS-2, UCS-4, ASCII, ISO-8859-1, 218 other single-byte charsets, the
CJK multi-byte charsets and ISO-2022-JP, -JP-2 and -KR (1,093 of glibc's 1,180 charset names), and fails with
`iconv(): conversion of charset "X" is not supported by twig-rs` for the others (ISO-2022-CN, UTF-7, JIS X 0213,
the EBCDIC double-byte codepages, ...). The `glibc-iconv` feature adds them through the `twig-iconv` crate:

```toml
twig = { git = "https://github.com/Nercury/twig-rs", features = ["glibc-iconv"] }
```

`twig-iconv` reproduces glibc's iconv by following glibc's sources, so it is licensed under the **GNU LGPL 2.1 or
later**, unlike the rest of twig-rs: a program built with the feature contains LGPL code and must meet the LGPL's
conditions when it is distributed. Without the feature nothing LGPL-licensed is compiled in. An environment can also
be given a converter explicitly (`EnvironmentOptions::iconv_backend`), for example `twig_iconv::GlibcIconv` or one of
the program's own.

## Examples

[`examples/README.md`](examples/README.md) indexes the examples by task: a first program, templates on disk and
embedded in the binary, serde data, error reports, reloading edited templates, a Symfony template with small
versions of `path()`, `asset()` and `|trans`, `dump()`, filters, host objects, extensions, tags and node classes,
the sandbox, and the lexer and parser. Each one runs on its own:

```bash
cargo run --example hello
cargo run --example errors
cargo run --example symfony_shims
```

Web framework integrations are in [`examples-web/`](examples-web/README.md).

## Performance

[`research/benchmarks/README.md`](research/benchmarks/README.md) compares twig-rs with PHP Twig over the scenarios
of the criterion benchmarks in [`benches/`](benches/README.md) (measured on 2026-11-27, both engines producing
identical output): twig-rs compiles templates 10.3 to 11.8 times faster than PHP Twig; with warm caches it renders
the escaping-heavy scenario 4.7 times faster, inheritance 2.1 times, loops, macros and dates 1.2 to 1.5 times
faster, and the filters scenario 1.02 times slower (against PHP with OPcache and the tracing JIT: 1.1 to 4.1 times
faster, filters 1.21 times slower). Two profiling passes made rendering about 2.4 to 5.2 times faster. twig-rs does
not choose a global allocator; on Windows, hosts that render a lot gain from a fast one such as `mimalloc`.

## Layout

| Path | Contents |
|---|---|
| `src/` (crate `twig`) | lexer, parser, node visitors, code generator, VM, runtime, extensions, loaders |
| `crates/twig-value` | PHP 8.5 value model, operators, comparison, conversions and the PHP builtins Twig calls |
| `crates/twig-iconv` | (optional, LGPL-2.1-or-later) glibc's `iconv()` for every charset, behind the `glibc-iconv` feature |
| `crates/twig-unicode` | Unicode 17.0 tables and mbstring-compatible case mapping |
| `crates/twig-pcre` | PCRE2 10.44 with PHP's `preg_match()` semantics |
| `crates/twig-timelib`, `crates/twig-date` | timelib port with timezonedb 2026.6, PHP's `DateTime` family |
| `crates/twig-test-support` | (development only) Twig's integration fixtures as values, PHP test classes |
| `crates/twig-fuzz` | (development only) differential testing against the PHP oracle |
| `tests/` | Twig's fixture suite, ported PHPUnit tests, oracle-generated vectors, fuzz regression vectors |
| `benches/` | criterion benchmarks |
| `plans/`, `reference/`, `research/` | open work, facts about the target, investigations (including the PHP oracle) |

## Contributing

PHP decides what is correct. [`research/php-oracle`](research/php-oracle/README.md) runs Twig 3.31.1 on PHP 8.5.13
in Docker and answers JSON batches: render templates, evaluate PHP, run an upstream fixture. A change to template
behaviour goes like this:

1. Reproduce the difference with [`twig-fuzz`](crates/twig-fuzz/src/lib.rs) (`cargo run -p twig-fuzz -- help`):
   `twig-fuzz oracle` runs a batch of cases through PHP, `twig-fuzz diff` compares the results with twig-rs, and
   `twig-fuzz drive` does both, then clusters and minimises the mismatches (`twig-fuzz generate` writes random
   batches).
2. Port the fix from the upstream sources (Twig 3.31.1, php-src 8.5.13), keeping their algorithm and verbatim
   messages, and cite them in the doc comments ([`reference/conventions.md`](reference/conventions.md)).
3. Pin the behaviour with oracle-generated vectors: regression vectors in `tests/vectors/fuzz/` (rules in its
   [README](tests/vectors/fuzz/README.md); `twig-fuzz replay --update` removes the marker of a fixed vector) or
   vector files next to the tests.
4. There is no hosted CI: the local check list of [`reference/conventions.md`](reference/conventions.md) must pass
   (formatting, clippy, the tests with and without `--all-features`, the documentation, the MSRV build and
   `cargo deny check`). The tests need no Docker.

Open work is listed in [`plans/`](plans/roadmap.md): the roadmap, the engine's remaining work and the product plan
with the first release.

## Licence

twig-rs is distributed under the BSD 3-Clause licence ([`LICENSE`](LICENSE)). It contains code ported from Twig
(BSD-3-Clause), PHP (PHP License 3.01), the Zend Engine (Zend Engine License 2.00) and other third-party sources and
data, listed in [`NOTICE`](NOTICE); the `license` field of each crate combines the licences of what that crate
contains. The exception is the optional `twig-iconv` crate (the `glibc-iconv` feature), which follows the GNU C
Library's iconv sources and is distributed under the GNU Lesser General Public License 2.1 or later
([`crates/twig-iconv/LICENSE`](crates/twig-iconv/LICENSE)).
