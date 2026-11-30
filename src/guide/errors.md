Errors and PHP diagnostics: Twig's messages, reports with the template source, warnings and deprecations.

# Errors

Every failure is an [`Error`]. Its [`kind`](crate::Error::kind) is the PHP exception class it stands for
([`ErrorKind::Syntax`], [`ErrorKind::Loader`], [`ErrorKind::Runtime`], the sandbox's), and it displays exactly like
Twig's `getMessage()`: the message with the template name and line. [`raw_message`](crate::Error::raw_message),
[`template_line`](crate::Error::template_line) and [`source_context`](crate::Error::source_context) give the parts.

A PHP throwable that is not a Twig error (a `DivisionByZeroError`, a `ValueError` of a PHP function, an
exception of a host object) is [`ErrorKind::Php`], and [`Error::php_error`] gives its class and message. Thrown
inside a template, it is wrapped the way Twig wraps it: a runtime error `An exception has been thrown during the
rendering of a template ("...")` with the throwable as its [`previous`](crate::Error::previous) error.

```
use twig::{Array, ArrayLoader, Environment, EnvironmentOptions, ErrorKind};

let loader = ArrayLoader::new([
    ("user", "{% if user.admin %}\n{{ user.name }}\n{% endif %}"),
    ("division", "{{ 1 / 0 }}"),
    ("syntax", "{{ 1 + }}"),
]);
let env = Environment::with_options(loader, EnvironmentOptions { strict_variables: true, ..Default::default() });

let error = env.render("user", Array::new()).unwrap_err();
assert_eq!(error.kind(), ErrorKind::Runtime);
assert_eq!(error.to_string(), "Variable \"user\" does not exist in \"user\" at line 1.");
assert_eq!((error.raw_message(), error.template_line()), ("Variable \"user\" does not exist.", 1));

let error = env.render("division", Array::new()).unwrap_err();
assert_eq!(
    error.to_string(),
    "An exception has been thrown during the rendering of a template (\"Division by zero\") in \"division\" \
     at line 1.",
);
let previous = error.previous().map(ToString::to_string);
assert_eq!(previous.as_deref(), Some("DivisionByZeroError: Division by zero"));

let error = env.render("syntax", Array::new()).unwrap_err();
assert_eq!(error.kind(), ErrorKind::Syntax);
# Ok::<(), twig::Error>(())
```

# Reports with the template source

`{}` is only Twig's message. For people, `{:#}` and `{:?}` print a [report](crate::Error#reports): the class and message,
the template and line, the source lines around the line with the line marked (`>`) and a caret under the column
when it is known, then the previous errors, so the error a `fn main() -> twig::Result<()>` returns or an
`unwrap()` panics with shows where the template failed (`{:#?}` lists the fields instead).
[`Error::source_excerpt`] gives the parts of the excerpt (name, path, line, column, the numbered lines) for an
error page or a log line of a development build, without `debug`: an environment keeps the code of the templates
it compiles for the excerpt, while their source context keeps Twig's empty code. `examples/errors.rs` prints a
syntax error, a runtime error and a wrapped PHP exception each way.

```
use twig::{Array, ArrayLoader, Environment};

let env = Environment::new(ArrayLoader::new([(
    "index.html",
    "<ul>\n{% for item in items %}\n  <li>{{ item|upper }</li>\n{% endfor %}\n</ul>",
)]));
let error = env.render("index.html", Array::new()).unwrap_err();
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
5 | </ul>"#,
);

// the parts, for an HTML error page (escape them there)
let excerpt = error.source_excerpt(1).expect("the error has a line");
for (number, line) in excerpt.numbered_lines() {
    let marker = if number == excerpt.line { ">" } else { " " };
    println!("{marker}{number:>4} {line}");
}
assert_eq!(excerpt.error_line(), Some("  <li>{{ item|upper }</li>"));
# Ok::<(), twig::Error>(())
```

# PHP warnings and deprecations

PHP warnings, notices and deprecations (`Array to string conversion`, Twig's own deprecations, those of
deprecated callables) do not stop PHP. twig-rs never prints them: the environment's
[`DiagnosticsPolicy`](crate::runtime::DiagnosticsPolicy) ignores them (the default), records them (`Collect`; read them
with [`take_notices`](crate::Environment::take_notices)), or turns warnings and notices into `ErrorException`s (`Error`,
what PHPUnit does in Twig's own test suite).

```
use twig::runtime::DiagnosticsPolicy;
use twig::{Array, ArrayLoader, Environment};

let env = Environment::new(ArrayLoader::new([("index", "{{ [1, 2] ~ '' }} {{ 'x'|spaceless }}")]));
env.set_diagnostics_policy(DiagnosticsPolicy::Collect);
assert_eq!(env.render("index", Array::new())?, "Array x");
let notices: Vec<String> = env.take_notices().iter().map(ToString::to_string).collect();
assert_eq!(
    notices,
    [
        // reported when the template is compiled
        "Deprecated: Since twig/twig 3.12: Twig Filter \"spaceless\" is deprecated in index at line 1.",
        // reported when it renders
        "Warning: Array to string conversion",
    ],
);

env.set_diagnostics_policy(DiagnosticsPolicy::Error);
assert_eq!(
    env.render("index", Array::new()).unwrap_err().to_string(),
    "An exception has been thrown during the rendering of a template (\"Array to string conversion\") in \
     \"index\" at line 1.",
);
# Ok::<(), twig::Error>(())
```

[`Error::php_error`]: crate::Error::php_error
[`Error::source_excerpt`]: crate::Error::source_excerpt
[`ErrorKind::Loader`]: crate::ErrorKind::Loader
[`ErrorKind::Php`]: crate::ErrorKind::Php
[`ErrorKind::Runtime`]: crate::ErrorKind::Runtime
[`ErrorKind::Syntax`]: crate::ErrorKind::Syntax
[`Error`]: crate::Error
