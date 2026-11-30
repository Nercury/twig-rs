//! Errors: what a syntax error, a strict-variables error and a PHP exception thrown inside a template look like, and
//! how a program presents them.
//!
//! - `{error}` is Twig's `getMessage()`, byte for byte: the message with the template name and line.
//! - `{error:#}` and `{error:?}` are a report for people: the PHP class, the message, the source lines around the
//!   error with a caret under the column when it is known, and the previous errors. `fn main() -> twig::Result<()>`
//!   and `unwrap()` print this report.
//! - `kind()`, `class_name()` and `source_excerpt()` give the parts, for a web handler's error page or a log line.
//!
//! ```bash
//! cargo run --example errors
//! ```

use twig::{Array, ArrayLoader, Environment, EnvironmentOptions, ErrorKind, context};

const PAGE: &str = "<ul>
{% for item in items %}
  <li>{{ item|upper }</li>
{% endfor %}
</ul>
";

const PROFILE: &str = "<h1>Profile</h1>
{% if user.admin %}(admin){% endif %}
<p>{{ user.name }}</p>
";

const STATS: &str = "<h1>Stats</h1>
Average: {{ sum / count }}
";

fn main() {
    // `strict_variables` (Twig's default is off) turns a missing variable or attribute into an error instead of an
    // empty string: a good setting for development.
    let env = Environment::with_options(
        ArrayLoader::new([
            ("page.html.twig", PAGE),
            ("profile.html.twig", PROFILE),
            ("stats.html.twig", STATS),
        ]),
        EnvironmentOptions {
            strict_variables: true,
            ..Default::default()
        },
    );

    let renders = [
        // a syntax error: `}` instead of `}}`, found when the template is compiled
        ("page.html.twig", Array::new()),
        // a runtime error: `user` has no `name` (with `strict_variables`; without it, nothing is printed)
        (
            "profile.html.twig",
            context! { user => context! { admin => true } },
        ),
        // a PHP exception thrown inside a template, wrapped the way Twig wraps it
        ("stats.html.twig", context! { sum => 10, count => 0 }),
    ];

    for (name, context) in renders {
        let Err(error) = env.render(name, context) else {
            unreachable!("every template of this example fails");
        };
        println!("=== {name}");
        println!("--- {{error}}: Twig's message");
        println!("{error}");
        println!("--- {{error:#}}: the report");
        println!("{error:#}");
        println!("--- the parts");
        println!("kind: {:?}, class: {}", error.kind(), error.class_name());
        if let Some(excerpt) = error.source_excerpt(0) {
            println!(
                "excerpt: {} line {}, column {:?}: {:?}",
                excerpt.name,
                excerpt.line,
                excerpt.column,
                excerpt.error_line().unwrap_or_default()
            );
        }
        // what a web handler would do with it
        let status = match error.kind() {
            ErrorKind::Loader => "404 Not Found",
            _ => "500 Internal Server Error",
        };
        println!("HTTP status: {status}");
        println!();
    }

    // `Display` alone, as a log line would print it, for a template that does not exist.
    if let Err(error) = env.render("missing.html.twig", Array::new()) {
        println!("=== missing.html.twig\n{error}");
    }
}
