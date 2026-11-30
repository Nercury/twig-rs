//! Filters made of Rust closures: typed parameters with PHP's conversions (`TwigFilter::typed`), parameters with
//! names and defaults (named arguments in templates), a filter whose output is HTML, a filter that reads the template
//! context, a filter made with `TwigFilter::from_fn` for full control, and the errors for wrong arguments.
//!
//! ```bash
//! cargo run --example custom_filter
//! ```

use std::collections::HashMap;

use twig::extension::Call;
use twig::value::convert;
use twig::{ArrayLoader, CallableParameter, Environment, TwigFilter, context};

const POST: &str = r#"<h1>{{ post.title|truncate(24) }}</h1>
<p class="lead">{{ post.title|truncate(ellipsis: " [...]", length: "16") }}</p>
{{ post.body|paragraphs }}
<footer>{{ "posted_by"|trans }} {{ post.author }} ({{ post.words|words }})</footer>
"#;

fn main() -> twig::Result<()> {
    let env = Environment::new(ArrayLoader::new([
        ("post.html.twig", POST),
        ("typo.html.twig", "{{ post.title|truncate(lenght: 10) }}"),
        ("type.html.twig", "{{ post.title|truncate([10]) }}"),
    ]));

    // `{{ text|truncate }}`, `{{ text|truncate(10) }}`, `{{ text|truncate(ellipsis: "") }}`: the first parameter
    // receives the input, the others the arguments, converted as PHP converts the arguments of a closure
    // `function (string $value, int $length = 30, string $ellipsis = '...')` (`"16"` becomes `16`).
    env.add_filter(
        TwigFilter::typed("truncate", |text: String, length: i64, ellipsis: String| {
            let length = usize::try_from(length).unwrap_or(0);
            if text.chars().count() <= length {
                return text;
            }
            text.chars().take(length).collect::<String>() + &ellipsis
        })
        .params([
            CallableParameter::optional("length", 30),
            CallableParameter::optional("ellipsis", "..."),
        ]),
    )?;

    // `{{ text|paragraphs }}` returns HTML: the input is escaped first (`pre_escape`) and the result is not escaped
    // again (`is_safe`).
    env.add_filter(
        TwigFilter::typed("paragraphs", |html: String| {
            html.split("\n\n")
                .map(|paragraph| format!("<p>{}</p>", paragraph.trim()))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .pre_escape("html")
        .is_safe(["html"]),
    )?;

    // `{{ "key"|trans }}` looks the key up for the `locale` of the template context (`needs_context`): a closure that
    // takes the `Call` first reads it. The closure owns its catalogue.
    let catalogue = HashMap::from([
        (("en", "posted_by"), "Posted by"),
        (("lt", "posted_by"), "Paskelbė"),
    ]);
    env.add_filter(
        TwigFilter::typed("trans", move |call: &mut Call<'_>, key: String| {
            let locale = match call.context().get_str(b"locale") {
                Some(locale) => convert::to_string(locale, call.diagnostics())?.to_string(),
                None => "en".to_owned(),
            };
            let text = catalogue.get(&(locale.as_str(), key.as_str()));
            let text = text.map(|text| (*text).to_owned());
            Ok::<_, twig::value::PhpError>(text.unwrap_or(key))
        })
        .needs_context(),
    )?;

    // `TwigFilter::from_fn` gives full control: the closure receives the arguments as PHP values (here, anything
    // countable) and converts them itself.
    env.add_filter(
        TwigFilter::from_fn("words", [], |call, args| {
            let count = match &args[0] {
                twig::Value::Array(words) => words.len(),
                other => convert::to_string(other, call.diagnostics())?
                    .to_string_lossy()
                    .split_whitespace()
                    .count(),
            };
            Ok(format!("{count} words"))
        })
        .build(),
    )?;

    let post = context! {
        title => "Twig templates in Rust, rendered like PHP renders them",
        body => "Filters are Rust closures.\n\nTheir <em>input</em> is escaped before they run.",
        author => "Fabien",
        words => ["Filters", "are", "closures"],
    };
    print!(
        "{}",
        env.render("post.html.twig", context! { locale => "lt", post })?
    );

    // Arguments are checked against the parameters at compile time, and against the parameter types when the
    // template runs, with Twig's and PHP's messages.
    for template in ["typo.html.twig", "type.html.twig"] {
        let post = context! { title => "Typo" };
        if let Err(error) = env.render(template, context! { post }) {
            eprintln!("{}: {error}", error.class_name());
        }
    }
    Ok(())
}
