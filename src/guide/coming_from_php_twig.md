Coming from PHP Twig: the PHP API next to twig-rs's, and what "copy-pasted templates" covers.

Templates need no changes: twig-rs renders them as Twig 3.31.1 on PHP 8.5.13 does, byte for byte, with the same
error messages. What changes is the host code around them, which is Rust. Functions that a Symfony application gets
from Symfony or the Twig Extra bundles (`path()`, `asset()`, `|trans`, `form_*()`, ...) are not Twig's; see
[whats_included](crate::guide::whats_included).

# The API side by side

| PHP Twig | twig-rs |
|---|---|
| `new Environment($loader, ['debug' => true, 'strict_variables' => true])` | `Environment::with_options(loader, EnvironmentOptions { debug: true, strict_variables: true, ..Default::default() })` |
| `new FilesystemLoader('templates')`, `->addPath($path, 'admin')` | `FilesystemLoader::new(["templates"])?`, `.add_path(path, "admin")?` (PHP's argument order) |
| `new ArrayLoader(['index' => '...'])` | `ArrayLoader::new([("index", "...")])` |
| `new ChainLoader([$a, $b])` | `ChainLoader::new([Arc::new(a) as Arc<dyn Loader>, Arc::new(b)])` |
| `$twig->render('index.twig', ['name' => 'x'])` | `env.render("index.twig", context! { name => "x" })?` |
| `$twig->load('index.twig')->renderBlock('title', [...])` | `env.load("index.twig")?.render_block("title", context! { ... })?` |
| `$twig->createTemplate('{{ x }}')` | `env.create_template(b"{{ x }}", None)?` |
| `$twig->addGlobal('site', 'Example')` | `env.add_global("site", "Example")?` |
| `$twig->addExtension(new DebugExtension())` | `env.add_extension(DebugExtension::new())?` |
| `new TwigFilter('shout', fn (string $s, int $times = 1) => ...)` | `TwigFilter::typed("shout", \|s: String, times: i64\| ...).params([CallableParameter::optional("times", 1)])` |
| `new TwigFunction('greet', ..., ['is_safe' => ['html']])` | `TwigFunction::typed("greet", ...).is_safe(["html"])` |
| `class AppExtension extends AbstractExtension` | `impl Extension for AppExtension` |
| a PHP class with getters | [`ObjectBuilder`] or an [`Object`] implementation; `user.name` finds `getName()` as in PHP ([objects](crate::guide::objects)) |
| `new Markup('<b>x</b>', 'UTF-8')` | `Markup::html("<b>x</b>")` |
| `'cache' => '/path/to/cache'` | none: an environment compiles each template once, in memory |
| `'auto_reload' => true` | `EnvironmentOptions { auto_reload: Some(true), .. }` (it follows `debug`, as in Twig) |
| `Twig\Error\SyntaxError`, `LoaderError`, `RuntimeError` | [`ErrorKind::Syntax`], `Loader`, `Runtime`; `error.class_name()` gives the PHP class |
| `$e->getMessage()`, `getTemplateLine()`, `getSourceContext()` | `error.to_string()`, `template_line()`, `source_context()` |
| `SandboxExtension` and a `SecurityPolicy` | [`Sandbox`](crate::runtime::Sandbox) and a strict [`SecurityPolicy`] (Twig 3.29's model) |
| PHP warnings and deprecations (`E_USER_DEPRECATED`) | the environment's [`DiagnosticsPolicy`](crate::runtime::DiagnosticsPolicy) |

In code:

```php
$twig = new \Twig\Environment(new \Twig\Loader\ArrayLoader([
    'index' => '{{ name|shout(times: 2) }}',
]), ['strict_variables' => true]);
$twig->addFilter(new \Twig\TwigFilter('shout', fn (string $s, int $times = 1) => strtoupper($s).str_repeat('!', $times)));
echo $twig->render('index', ['name' => 'twig']);
```

```
use twig::{ArrayLoader, CallableParameter, Environment, EnvironmentOptions, TwigFilter, context};

let env = Environment::with_options(
    ArrayLoader::new([("index", "{{ name|shout(times: 2) }}")]),
    EnvironmentOptions { strict_variables: true, ..Default::default() },
);
env.add_filter(
    TwigFilter::typed("shout", |s: String, times: i64| s.to_uppercase() + &"!".repeat(times.max(0) as usize))
        .params([CallableParameter::optional("times", 1)]),
)?;
assert_eq!(env.render("index", context! { name => "twig" })?, "TWIG!!");
# Ok::<(), twig::Error>(())
```

# Values are PHP values

Template data is converted into PHP values ([data](crate::guide::data)), and every operation on them follows PHP:
`"1"` keys become the integer `1`, `1.0` prints as `1`, `"abc" == 0` is false (PHP 8), floats print with
`precision=14`, dates use PHP's timezone database. A typed filter's arguments are converted as PHP converts the
arguments of a closure with the same parameter types, with PHP's `TypeError` messages.

# What "exact" does not cover

- PHP code: there is no interpreter, so PHP functions named as callables (`map('strtoupper')`) do not exist; host
  functionality is Rust ([whats_included](crate::guide::whats_included#not-available-php-code)).
- Messages that would show PHP internals (generated class names, closure file names, object handle numbers),
  unseeded randomness and recursion limits:
  [`reference/deviations.md`](https://github.com/Nercury/twig-rs/blob/master/reference/deviations.md) lists each
  one with what twig-rs does instead.

Anything else that renders differently from PHP is a bug. A report needs the template, its data and PHP's output;
the repository's PHP oracle (Twig 3.31.1 on PHP 8.5.13 in Docker) reproduces it.

[`ErrorKind::Syntax`]: crate::ErrorKind::Syntax
[`ObjectBuilder`]: crate::ObjectBuilder
[`Object`]: crate::Object
[`SecurityPolicy`]: crate::SecurityPolicy
