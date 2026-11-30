//! The development error page: what failed and where, with the template lines around the error
//! ([`twig::Error::source_excerpt`]). Written in Rust rather than as a template, so that it shows even when the
//! templates themselves are broken. Never shown with `debug` off: production renders `errors/500.html.twig`.

use std::fmt::Write as _;

/// The lines shown before and after the failing line.
const RADIUS: usize = 3;

/// The page for an error.
pub fn page(status: u16, error: &twig::Error) -> String {
    let mut html = String::new();
    let _ = write!(
        html,
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>{status} {}</title>\n\
         <style>{STYLE}</style>\n</head>\n<body>\n<h1>{}</h1>\n<p class=\"message\">{}</p>\n",
        escape(error.class_name()),
        escape(error.class_name()),
        escape(&error.message()),
    );
    if let Some(excerpt) = error.source_excerpt(RADIUS) {
        let location = if excerpt.path.is_empty() {
            &excerpt.name
        } else {
            &excerpt.path
        };
        let column = excerpt
            .column
            .map(|column| format!(", column {column}"))
            .unwrap_or_default();
        let _ = write!(
            html,
            "<p class=\"location\">{} line {}{column}</p>\n<pre>",
            escape(location),
            excerpt.line
        );
        for (number, line) in excerpt.numbered_lines() {
            let class = if number == excerpt.line {
                " class=\"error\""
            } else {
                ""
            };
            let _ = writeln!(html, "<span{class}>{number:>5} | {}</span>", escape(line));
        }
        html.push_str("</pre>\n");
    }
    // the previous errors: the PHP exception a template call threw, ...
    let mut previous: Option<&dyn std::error::Error> = error.previous().map(|error| error as _);
    while let Some(error) = previous {
        let _ = writeln!(
            html,
            "<p class=\"previous\">Caused by: {}</p>",
            escape(&error.to_string())
        );
        previous = error.source();
    }
    let _ = write!(
        html,
        "<details><summary>Report</summary><pre>{}</pre></details>\n\
         <p class=\"note\">Development page (debug on). Production renders errors/500.html.twig.</p>\n</body>\n</html>\n",
        escape(&format!("{error:#}")),
    );
    html
}

/// Escapes text for HTML (Twig's `html` strategy: `&`, `<`, `>`, `"`, `'`).
fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#039;"),
            c => escaped.push(c),
        }
    }
    escaped
}

const STYLE: &str = "body{font:15px/1.5 system-ui,sans-serif;margin:2rem;max-width:70rem}\
h1{color:#b00020;font-size:1.3rem}.message{font-size:1.1rem}pre{background:#f6f6f6;padding:1rem;overflow-x:auto}\
pre span{display:block}pre span.error{background:#ffe0e0;font-weight:bold}.note{color:#666}";

#[cfg(test)]
mod tests {
    use twig::{Array, ArrayLoader, Environment};

    #[test]
    fn the_page_marks_the_failing_line_and_escapes_the_source() {
        let env = Environment::new(ArrayLoader::new([(
            "page.html.twig",
            "<p>\n{{ include('<missing>') }}\n</p>",
        )]));
        let error = env.render("page.html.twig", Array::new()).unwrap_err();
        let page = super::page(500, &error);
        assert!(page.contains("<h1>Twig\\Error\\LoaderError</h1>"), "{page}");
        assert!(
            page.contains(
                "<span class=\"error\">    2 | {{ include(&#039;&lt;missing&gt;&#039;) }}</span>"
            ),
            "{page}"
        );
        assert!(page.contains("page.html.twig line 2"), "{page}");
    }
}
