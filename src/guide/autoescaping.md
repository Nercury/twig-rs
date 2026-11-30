Autoescaping: the strategies, safe HTML, and opting out.

As in Twig, printed expressions are escaped for HTML by default. The `autoescape` option
([`EnvironmentOptions::autoescape`]) sets the default strategy: `"html"`, `"js"`, `"css"`, `"url"`,
`"html_attr"`, `"name"` (chosen by the template name: `.js.twig` and `.json.twig` are escaped for JavaScript,
`.css.twig` for CSS, `.txt.twig` not at all, everything else for HTML), a callback of the template name, or
[`DefaultStrategy::Disabled`](crate::escaper::DefaultStrategy::Disabled). Templates switch strategies with
`{% autoescape 'js' %}`, escape explicitly with the `escape` filter (`|e('url')`) and opt out with `|raw`.

What is safe already is not escaped again: [`Markup`] values (Twig's `Twig\Markup`; [`Markup::html`] makes one of
trusted HTML), the output of filters and functions declared safe for the strategy (their `is_safe` option, see
[Filters, functions and tests](crate::guide::extending#filters-functions-and-tests)), macro calls, `include()` and captured blocks.
Custom strategies are closures registered on the environment's
[`escaper_runtime`](crate::Environment::escaper_runtime).

```
use twig::{ArrayLoader, Environment, Markup, context};

let env = Environment::new(ArrayLoader::new([(
    "index",
    "{{ text }} {{ text|raw }} {{ html }} <a href=\"?q={{ text|e('url') }}\"> \
     <script>let text = '{% autoescape 'js' %}{{ text }}{% endautoescape %}';</script>",
)]));
let context = context! {
    text => "<b>R&D</b>",
    html => Markup::html("<i>safe</i>"),
};
assert_eq!(
    env.render("index", context)?,
    "&lt;b&gt;R&amp;D&lt;/b&gt; <b>R&D</b> <i>safe</i> <a href=\"?q=%3Cb%3ER%26D%3C%2Fb%3E\"> \
     <script>let text = '\\u003Cb\\u003ER\\u0026D\\u003C\\/b\\u003E';</script>",
);
# Ok::<(), twig::Error>(())
```

[`EnvironmentOptions::autoescape`]: crate::EnvironmentOptions::autoescape
[`Markup::html`]: crate::Markup::html
[`Markup`]: crate::Markup
