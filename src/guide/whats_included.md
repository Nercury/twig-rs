What is included: Twig's core, exactly; what comes from Symfony and the Twig Extra bundles instead, the error a
template gets for it, and how to add simple versions.

# Twig's core, exactly

twig-rs is Twig: every core tag, filter, function, test and operator of Twig 3.31.1, the escaper with every
strategy, the sandbox, the debug extension (`dump()`) and the string-loader extension (`template_from_string()`),
and the array, filesystem and chain loaders. The [Twig documentation](https://twig.symfony.com/doc/3.x/) describes
all of it, and its reference pages apply as they are.

twig-rs targets one configuration: **Twig 3.31.1 on PHP 8.5.13** (64-bit, with PHP's built-in ini defaults such
as `precision=14`, `serialize_precision=-1` and `date.timezone=UTC`) and the libraries PHP bundles: PCRE2 10.44
for the `matches` operator, timelib 2022.17 with timezonedb 2026.6 for dates, and mbstring's Unicode 17.0 tables
for case mapping. For a template, "the same" means the same output bytes, the same error class, message,
template name and line, and the same PHP warnings and deprecations. PHP running Twig in Docker is the reference:
all runnable cases of Twig's integration fixtures pass, Twig's behaviour-level PHPUnit tests are ported, and
differential fuzzing compares the two on generated templates and data.

What cannot or deliberately does not match is listed, with what twig-rs does instead, in
[`reference/deviations.md`](https://github.com/Nercury/twig-rs/blob/master/reference/deviations.md): messages
that would show PHP internals (generated class files, closure file names, object handle numbers), unseeded
randomness, recursion limits, the charsets twig-rs does not convert yet, and host APIs that have no PHP
equivalent. Any other difference is a bug: report the template, its data and PHP's output.

# Extensions to register

As in PHP, a new environment has the core, escaper and optimizer extensions. The others are registered by the
host, as Symfony registers them:

| Twig needs | Register | Notes |
|---|---|---|
| `dump()` | [`DebugExtension`] | prints PHP's `var_dump()` output, and only when the `debug` option is on |
| `template_from_string()` | [`StringLoaderExtension`] | |
| `{% sandbox %}`, `include(..., sandboxed = true)` | [`SandboxExtension`] | deprecated by Twig 3.29: see [the sandbox](crate::guide::sandbox) |

```
use twig::{ArrayLoader, DebugExtension, Environment, EnvironmentOptions, context};

let env = Environment::with_options(
    ArrayLoader::new([("index", "{{ dump(answer) }}")]),
    EnvironmentOptions { debug: true, ..Default::default() },
);
env.add_extension(DebugExtension::new())?;
assert_eq!(env.render("index", context! { answer => 42 })?, "int(42)\n");
# Ok::<(), twig::Error>(())
```

`examples/debug_dump.rs` shows `dump()` with and without `debug`.

# Not included: Symfony and the Twig Extra bundles

A template copied from a Symfony application often calls functions that are not Twig's. They come from Symfony's
TwigBridge and from the Twig Extra bundles, which are PHP packages of their own, and twig-rs does not provide them:

| In the template | Comes from |
|---|---|
| `path()`, `url()` | Symfony's routing (`RoutingExtension`) |
| `asset()`, `asset_version()` | Symfony's assets (`AssetExtension`) |
| `\|trans`, `{% trans %}`, `{% trans_default_domain %}` | Symfony's translation (`TranslationExtension`) |
| `form_start()`, `form_widget()`, `form_row()`, ..., `{% form_theme %}` | Symfony's forms (`FormExtension`) |
| `csrf_token()` | Symfony's CSRF protection (`CsrfExtension`) |
| `is_granted()`, `logout_path()` | Symfony's security (`SecurityExtension`, `LogoutUrlExtension`) |
| `app` (`app.user`, `app.request`, `app.session`, ...) | Symfony's `AppVariable` global |
| `render(controller(...))` | Symfony's `HttpKernelExtension` |
| `format_date`, `format_currency`, `country_name`, ... | Twig Extra `intl-extra` |
| `markdown_to_html`, `html_to_markdown` | Twig Extra `markdown-extra` |
| `html_classes()`, `data_uri` | Twig Extra `html-extra` |
| `u`, `slug` | Twig Extra `string-extra` |
| `inline_css`, `inky_to_html` | Twig Extra `cssinliner-extra`, `inky-extra` |
| `{% cache %}` | Twig Extra `cache-extra` |

Such a template fails when it is compiled, with Twig's own error, exactly as it would in a PHP project without the
package (a missing variable such as `app` prints nothing unless `strict_variables` is on):

```
use twig::{Array, ArrayLoader, Environment};

let env = Environment::new(ArrayLoader::new([
    ("page", "<a href=\"{{ path('home') }}\">{{ 'home.title'|trans }}</a>"),
    ("intl", "{{ post.date|format_date('long') }}"),
]));
assert_eq!(
    env.render("page", Array::new()).unwrap_err().to_string(),
    "Unknown \"path\" function in \"page\" at line 1.",
);
assert_eq!(
    env.render("intl", Array::new()).unwrap_err().to_string(),
    "Unknown \"format_date\" filter in \"intl\" at line 1.",
);
```

# Adding simple versions

Most of these are a few lines with a [typed function or filter](crate::guide::extending#filters-functions-and-tests),
registered before the first template is loaded. `examples/symfony_shims.rs` renders a template copied from a Symfony
application with versions of `path()`, `url()`, `asset()`, `|trans`, `csrf_token()` and the `app` variable; the core
of it:

```
use std::collections::HashMap;
use twig::ast::ConstantValue;
use twig::extension::Call;
use twig::value::{PhpError, convert};
use twig::{Array, ArrayLoader, CallableParameter, Environment, TwigFilter, TwigFunction, context};

let env = Environment::new(ArrayLoader::new([(
    "post",
    "<link href=\"{{ asset('app.css') }}\"><a href=\"{{ path('post', {id: post.id}) }}\">{{ 'read'|trans }}</a>",
)]));

// path(name, parameters = []): a route table instead of Symfony's router
let routes = HashMap::from([("post", "/posts/{id}"), ("home", "/")]);
env.add_function(
    TwigFunction::typed("path", move |call: &mut Call<'_>, name: String, parameters: Array| {
        let mut path = routes.get(name.as_str()).copied().unwrap_or("/").to_owned();
        for (key, value) in &parameters {
            let value = convert::to_string(value, call.diagnostics())?;
            path = path.replace(&format!("{{{key}}}"), &value.to_string_lossy());
        }
        Ok::<_, PhpError>(path)
    })
    .params([
        CallableParameter::required("name"),
        CallableParameter::optional("parameters", ConstantValue::Array(Vec::new())),
    ]),
)?;
// asset(path): a public URL with a version
env.add_function(TwigFunction::typed("asset", |path: String| format!("/build/{path}?v=3")).params(["path"]))?;
// message|trans: a catalogue lookup
let messages = HashMap::from([("read", "Read more")]);
env.add_filter(TwigFilter::typed("trans", move |message: String| {
    messages.get(message.as_str()).map_or(message.clone(), |text| text.to_string())
}))?;

assert_eq!(
    env.render("post", context! { post => context! { id => 7 } })?,
    "<link href=\"/build/app.css?v=3\"><a href=\"/posts/7\">Read more</a>",
);
# Ok::<(), twig::Error>(())
```

Tags such as `{% trans %}` need a token parser ([tags](crate::guide::extending#tags)); `examples/custom_node.rs`
has a `{% cache %}` tag. Symfony's forms are a framework of their own: render forms with macros
(`examples/templates/ui/forms.html.twig`) or, for form themes, with a
[`BlockChain`](crate::runtime::BlockChain) ([templates from Rust](crate::guide::templates_from_rust)).

# Not available: PHP code

There is no PHP interpreter: data is passed as PHP values made from Rust data, and filters, functions, tests,
extensions, loaders, security policies and the node classes of tags are Rust code. A PHP function named as a
callable (`map('strtoupper')`) fails with PHP's `Call to undefined function strtoupper()`; arrow functions
(`map(s => s|upper)`) work. Twig's `cache` option has no equivalent: an environment compiles each template once, in
memory.

# Charsets

Charset conversions (the `convert_encoding` filter, escaping under a `charset` other than UTF-8, and `reverse`,
`shuffle` and `random` under such a charset) are PHP's `iconv()`, which an environment's
[`iconv_backend`](crate::Environment::iconv_backend) implements. The default backend converts UTF-8, UTF-16, UTF-32,
UCS-2, UCS-4 (with their byte-order variants), ASCII, ISO-8859-1, 218 single-byte charsets (ISO-8859, Windows,
IBM PC, EBCDIC, KOI8, Mac, ISO 646, ...), the CJK multi-byte charsets (Shift_JIS, CP932, EUC-JP, GBK, GB18030,
GB 2312, Big5, Big5-HKSCS, EUC-KR, UHC, ...) and ISO-2022-JP, ISO-2022-JP-2 and ISO-2022-KR exactly like PHP on
glibc 2.41, and fails with `iconv(): conversion of charset "X" is not supported by twig-rs` for the other charsets
glibc knows (ISO-2022-CN, UTF-7, JIS X 0213, ...). The **`glibc-iconv`** cargo feature makes the backend of the
`twig-iconv` crate the default instead, with the clean-room converter for the charsets that crate does not port
(EUC-TW, JOHAB): together they convert nearly every charset glibc does. That crate follows glibc's
sources and is licensed under the GNU LGPL 2.1 or later, unlike the rest of twig-rs, so the feature puts LGPL code
into the program. [`EnvironmentOptions::iconv_backend`] chooses a backend for one environment.

[`DebugExtension`]: crate::DebugExtension
[`EnvironmentOptions::iconv_backend`]: crate::EnvironmentOptions::iconv_backend
[`SandboxExtension`]: crate::SandboxExtension
[`StringLoaderExtension`]: crate::StringLoaderExtension
