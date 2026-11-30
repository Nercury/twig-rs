//! A template copied from a Symfony application, rendered with small Rust versions of the Symfony helpers it calls.
//!
//! twig-rs is Twig, not Symfony: `path()`, `url()`, `asset()`, `|trans`, `csrf_token()`, the `app` variable and the
//! `form_*()` functions come from Symfony's TwigBridge, not from Twig, so a template that calls them fails with Twig's
//! `Unknown "path" function.` until the host provides them. Typed functions make simple versions a few lines each;
//! this example routes from a table, versions assets with a query string, translates from a map, and passes `app` as
//! an object in the context.
//!
//! ```bash
//! cargo run --example symfony_shims
//! ```

use std::collections::HashMap;

use twig::ast::ConstantValue;
use twig::extension::Call;
use twig::value::PhpError;
use twig::value::builtins::string::{http_build_query, rawurlencode};
use twig::{
    Array, ArrayLoader, CallableParameter, Environment, EnvironmentOptions, ObjectBuilder,
    TwigFilter, TwigFunction, Value, context,
};

/// `templates/blog/index.html.twig` of a Symfony application, unchanged.
const BLOG_INDEX: &str = r#"{% extends 'base.html.twig' %}

{% block title %}{{ 'blog.title'|trans }}{% endblock %}

{% block body %}
<link rel="stylesheet" href="{{ asset('css/blog.css') }}">
{% if app.user %}
<p>{{ 'blog.hello'|trans({'%name%': app.user.userIdentifier}) }}</p>
{% endif %}
{% for post in posts %}
<article>
  <h2><a href="{{ path('blog_post', {slug: post.slug}) }}">{{ post.title }}</a></h2>
  <a href="{{ url('blog_post', {slug: post.slug, page: 2}) }}">{{ 'blog.share'|trans }}</a>
</article>
{% endfor %}
<form method="post" action="{{ path('blog_subscribe') }}">
  <input type="hidden" name="_token" value="{{ csrf_token('subscribe') }}">
  <button>{{ 'blog.subscribe'|trans({}, 'messages', 'lt') }}</button>
</form>
{% endblock %}
"#;

const BASE: &str = r#"<!DOCTYPE html>
<title>{% block title %}{% endblock %}</title>
{% block body %}{% endblock %}
"#;

/// The routes: name and path pattern.
const ROUTES: &[(&str, &str)] = &[
    ("homepage", "/"),
    ("blog_post", "/blog/{slug}"),
    ("blog_subscribe", "/blog/subscribe"),
];

/// Symfony's router: placeholders are filled in, the other parameters become the query string, an unknown route is
/// an exception (Symfony's `RouteNotFoundException` message).
fn generate_path(call: &mut Call<'_>, name: &str, parameters: &Array) -> Result<String, PhpError> {
    let Some((_, pattern)) = ROUTES.iter().find(|(route, _)| *route == name) else {
        return Err(PhpError::exception(format!(
            "Unable to generate a URL for the named route \"{name}\" as such route does not exist."
        )));
    };
    let mut path = (*pattern).to_owned();
    let mut query = Array::new();
    for (key, value) in parameters {
        let placeholder = format!("{{{key}}}");
        if path.contains(&placeholder) {
            let value = rawurlencode(value, call.diagnostics())?;
            path = path.replace(&placeholder, &value.to_string_lossy());
        } else {
            query.insert(key.clone(), value.clone());
        }
    }
    if !query.is_empty() {
        let query = http_build_query(&Value::from(query), None, None, None, call.diagnostics())?;
        path = format!("{path}?{}", query.to_string_lossy());
    }
    Ok(path)
}

/// Registers the helpers on an environment, before its first template is loaded.
fn add_symfony_shims(env: &Environment, csrf_token: String) -> twig::Result<()> {
    // `path(name, parameters = [])` and `url(name, parameters = [])`
    let route_params = || {
        [
            CallableParameter::required("name"),
            CallableParameter::optional("parameters", ConstantValue::Array(Vec::new())),
        ]
    };
    env.add_function(
        TwigFunction::typed(
            "path",
            |call: &mut Call<'_>, name: String, parameters: Array| {
                generate_path(call, &name, &parameters)
            },
        )
        .params(route_params()),
    )?;
    env.add_function(
        TwigFunction::typed(
            "url",
            |call: &mut Call<'_>, name: String, parameters: Array| {
                Ok::<_, PhpError>(format!(
                    "https://example.com{}",
                    generate_path(call, &name, &parameters)?
                ))
            },
        )
        .params(route_params()),
    )?;

    // `asset(path)`: a public path with a version, as Symfony's version strategies make it
    env.add_function(
        TwigFunction::typed("asset", |path: String| {
            format!("/{}?v=42", path.trim_start_matches('/'))
        })
        .params(["path"]),
    )?;

    // `csrf_token(id)`: the token of the current session. A real application makes a random token per session and id
    // and checks it when the form is posted.
    env.add_function(
        TwigFunction::typed("csrf_token", move |id: String| format!("{csrf_token}-{id}"))
            .params(["id"]),
    )?;

    // `message|trans(arguments = [], domain = null, locale = null)`: a catalogue lookup, then the placeholders
    let catalogue: HashMap<(&str, &str), &str> = HashMap::from([
        (("en", "blog.title"), "Blog"),
        (("en", "blog.hello"), "Hello %name%!"),
        (("en", "blog.share"), "Share"),
        (("en", "blog.subscribe"), "Subscribe"),
        (("lt", "blog.subscribe"), "Prenumeruoti"),
    ]);
    env.add_filter(
        TwigFilter::typed(
            "trans",
            move |call: &mut Call<'_>,
                  message: String,
                  arguments: Array,
                  _domain: Option<String>,
                  locale: Option<String>| {
                let locale = locale.unwrap_or_else(|| "en".to_owned());
                let mut text = catalogue
                    .get(&(locale.as_str(), message.as_str()))
                    .map_or(message.clone(), |text| (*text).to_owned());
                for (placeholder, value) in &arguments {
                    let value = twig::value::convert::to_string(value, call.diagnostics())?;
                    text = text.replace(&placeholder.to_string(), &value.to_string_lossy());
                }
                Ok::<_, PhpError>(text)
            },
        )
        .params([
            CallableParameter::optional("arguments", ConstantValue::Array(Vec::new())),
            CallableParameter::optional("domain", ConstantValue::Null),
            CallableParameter::optional("locale", ConstantValue::Null),
        ]),
    )?;
    Ok(())
}

/// Symfony's `app` variable (`AppVariable`) for one request: `app.user`, `app.environment`, `app.debug`. It changes
/// with every request, so it goes into the context of each render rather than into a global.
fn app_variable(user: Option<&str>) -> Value {
    let user = user.map(|identifier| {
        let identifier = identifier.to_owned();
        ObjectBuilder::new("App\\Entity\\User")
            .method("getUserIdentifier", [], move |_, _, _| {
                Ok(identifier.clone())
            })
            .build()
    });
    Value::from(
        ObjectBuilder::new("Symfony\\Bridge\\Twig\\AppVariable")
            .method("getUser", [], move |_, _, _| Ok(user.clone()))
            .method("getEnvironment", [], |_, _, _| Ok("dev"))
            .method("getDebug", [], |_, _, _| Ok(true))
            .build(),
    )
}

fn main() -> twig::Result<()> {
    let env = Environment::with_options(
        ArrayLoader::new([
            ("base.html.twig", BASE),
            ("blog/index.html.twig", BLOG_INDEX),
            ("blog/form.html.twig", "{{ form_widget(form) }}"),
            ("blog/broken.html.twig", "{{ path('blog_archive') }}"),
        ]),
        EnvironmentOptions {
            strict_variables: true,
            ..Default::default()
        },
    );
    add_symfony_shims(&env, "c2Vzc2lvbg".to_owned())?;

    let posts = vec![
        context! { slug => "twig in rust", title => "Twig in Rust" },
        context! { slug => "shims", title => "Symfony helpers" },
    ];
    let context = context! { app => app_variable(Some("fabien")), posts };
    print!("{}", env.render("blog/index.html.twig", context)?);

    // What is not provided stays Twig's error: Symfony forms are a framework of their own, rendered here with macros
    // instead (see `examples/templates/ui/forms.html.twig`).
    let anonymous = || context! { app => app_variable(None), form => Array::new() };
    if let Err(error) = env.render("blog/form.html.twig", anonymous()) {
        println!("{error}");
    }
    // An exception of a helper is wrapped the way Twig wraps it.
    if let Err(error) = env.render("blog/broken.html.twig", anonymous()) {
        println!("{error}");
    }
    Ok(())
}
