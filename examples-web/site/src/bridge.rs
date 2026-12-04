//! Helpers with the names and signatures of Symfony's twig-bridge, so that templates written for a Symfony app keep
//! working: the `path`, `url`, `asset` and `csrf_token` functions, the `trans` filter and the `app` variable.
//!
//! **These are not Twig core.** twig-rs renders Twig's core (the tags, filters, functions and tests of Twig 3.31.1)
//! exactly like PHP does; Symfony's helpers live in symfony/twig-bridge and depend on Symfony's router, asset,
//! security and translation components, which this example replaces with small stand-ins: a fixed route table, a
//! version query string, the demo session store and a two-locale message catalogue.
//!
//! The helpers that need the request (`url`, `csrf_token`, `trans`) read it from the `app` variable in their context
//! ([`AppVariable::of`]). `app` is a per-render global (`TemplateWrapper::with_globals`), not a context variable, so
//! it is there inside macros too: Twig runs a macro with its arguments and the globals only, and `csrf_token()` is
//! typically called from a form macro.

use std::sync::{Arc, LazyLock};

use twig::extension::{Call, ConstantValue};
use twig::value::object::{
    CallArgs, ClassBuilder, ClassRef, FunctionKind, MethodParams, Object, ObjectBuilder, ObjectRef,
    Param, undefined_method,
};
use twig::value::{Diagnostics, PhpError, PhpResult, ThrowableClass, convert};
use twig::{Array, CallableParameter, Environment, TwigFilter, TwigFunction, Value, context};

use crate::RequestContext;
use crate::session::Sessions;

/// The routes: name and path pattern, with `{name}` for a parameter. The framework apps register the same paths.
pub const ROUTES: &[(&str, &str)] = &[
    ("home", "/"),
    ("items", "/items"),
    ("items_fragment", "/items/fragment"),
    ("item", "/items/{id}"),
    ("guestbook", "/guestbook"),
    ("feed", "/feed.xml"),
    ("email_preview", "/emails/welcome"),
    ("broken", "/broken"),
];

/// The version `asset()` appends (Symfony's `version` strategy).
pub const ASSET_VERSION: &str = "1";

/// The locales of the catalogue; the first is the default.
pub const LOCALES: &[&str] = &["en", "lt"];

/// Registers the helpers on an environment (before its first template is loaded).
///
/// # Errors
///
/// When the environment has loaded a template already.
pub fn register(env: &Environment, sessions: Arc<Sessions>) -> twig::Result<()> {
    let empty_array =
        || CallableParameter::optional("parameters", ConstantValue::Array(Vec::new()));

    // path(name, parameters = []): the path of a route (Symfony's RoutingExtension)
    env.add_function(
        TwigFunction::typed("path", |name: String, parameters: Array| {
            generate_path(&name, &parameters)
        })
        .params([CallableParameter::required("name"), empty_array()]),
    )?;

    // url(name, parameters = []): the absolute URL of a route
    env.add_function(
        TwigFunction::typed(
            "url",
            |call: &mut Call<'_>, name: String, parameters: Array| {
                let request = AppVariable::of(&call.context(), "url")?;
                Ok::<_, PhpError>(request.base_url + &generate_path(&name, &parameters)?)
            },
        )
        .params([CallableParameter::required("name"), empty_array()])
        .needs_context(),
    )?;

    // asset(path): the public URL of a file (Symfony's AssetExtension with a version strategy)
    env.add_function(
        TwigFunction::typed("asset", |path: String| {
            format!("/static/{}?v={ASSET_VERSION}", path.trim_start_matches('/'))
        })
        .params(["path"]),
    )?;

    // csrf_token(token_id): the session's CSRF token for a form (Symfony's CsrfExtension)
    env.add_function(
        TwigFunction::typed(
            "csrf_token",
            move |call: &mut Call<'_>, token_id: String| {
                let request = AppVariable::of(&call.context(), "csrf_token")?;
                Ok::<_, PhpError>(sessions.csrf_token(request.session(), &token_id))
            },
        )
        .params(["token_id"])
        .needs_context(),
    )?;

    // message|trans(arguments = [], domain = null, locale = null) (Symfony's TranslationExtension); the `Call`
    // first for the diagnostics of PHP's string conversion of the arguments
    env.add_filter(
        TwigFilter::typed(
            "trans",
            |call: &mut Call<'_>,
             id: String,
             arguments: Array,
             _domain: Option<String>,
             locale: Option<String>| {
                let locale = match locale {
                    Some(locale) => locale,
                    None => AppVariable::of(&call.context(), "trans")?.locale.to_owned(),
                };
                translate(&locale, &id, &arguments, call.diagnostics())
            },
        )
        .params([
            CallableParameter::optional("arguments", ConstantValue::Array(Vec::new())),
            CallableParameter::optional("domain", ConstantValue::Null),
            CallableParameter::optional("locale", ConstantValue::Null),
        ])
        .needs_context(),
    )?;
    Ok(())
}

/// The path of a route: its parameters replaced (percent-encoded), the other parameters as the query string, with
/// the messages of Symfony's exceptions for unknown routes and missing parameters.
///
/// # Errors
///
/// `RouteNotFoundException`, `MissingMandatoryParametersException`.
pub fn generate_path(name: &str, parameters: &Array) -> Result<String, PhpError> {
    let Some(&(_, pattern)) = ROUTES.iter().find(|(route, _)| *route == name) else {
        return Err(symfony_exception(
            "RouteNotFoundException",
            format!(
                "Unable to generate a URL for the named route \"{name}\" as such route does not exist."
            ),
        ));
    };
    let mut path = String::new();
    let mut used = Vec::new();
    let mut missing = Vec::new();
    let mut rest = pattern;
    while let Some(start) = rest.find('{') {
        let end = start
            + rest[start..]
                .find('}')
                .expect("patterns close their braces");
        path.push_str(&rest[..start]);
        let parameter = &rest[start + 1..end];
        match parameters.get_str(parameter.as_bytes()) {
            Some(value) if !matches!(value, Value::Null) => {
                path.push_str(&percent_encode(&scalar(value)?))
            }
            _ => missing.push(format!("\"{parameter}\"")),
        }
        used.push(parameter);
        rest = &rest[end + 1..];
    }
    path.push_str(rest);
    if !missing.is_empty() {
        return Err(symfony_exception(
            "MissingMandatoryParametersException",
            format!(
                "Some mandatory parameters are missing ({}) to generate a URL for route \"{name}\".",
                missing.join(", ")
            ),
        ));
    }
    // the other parameters, as http_build_query() writes them (nulls and nested arrays skipped)
    let mut query = Vec::new();
    for (key, value) in parameters.iter() {
        let key = key.to_string();
        if used.contains(&key.as_str()) || matches!(value, Value::Null | Value::Array(_)) {
            continue;
        }
        query.push(format!(
            "{}={}",
            percent_encode(&key),
            percent_encode(&scalar(value)?)
        ));
    }
    if !query.is_empty() {
        path.push('?');
        path.push_str(&query.join("&"));
    }
    Ok(path)
}

/// A scalar parameter as a string (`true` is `1`, as PHP converts it).
fn scalar(value: &Value) -> Result<String, PhpError> {
    let mut ignore = twig::value::Ignore;
    Ok(convert::to_string(value, &mut ignore)?.to_string())
}

/// RFC 3986 encoding of everything but the unreserved characters (PHP's `rawurlencode()`).
fn percent_encode(text: &str) -> String {
    let mut encoded = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                encoded.push(byte as char)
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

fn symfony_exception(class: &str, message: String) -> PhpError {
    let class = format!("Symfony\\Component\\Routing\\Exception\\{class}");
    PhpError::new(
        ThrowableClass::other(class, ThrowableClass::InvalidArgumentException),
        message,
    )
}

/// The name of the route whose pattern matches a path: fixed patterns first, then those with parameters (one path
/// segment per parameter).
pub fn route_for_path(path: &str) -> Option<&'static str> {
    let matches = |pattern: &str| {
        let (mut pattern, mut path) = (pattern.split('/'), path.split('/'));
        loop {
            match (pattern.next(), path.next()) {
                (None, None) => return true,
                (Some(p), Some(s)) if p.starts_with('{') && !s.is_empty() => {}
                (Some(p), Some(s)) if p == s => {}
                _ => return false,
            }
        }
    };
    let fixed = ROUTES.iter().filter(|(_, pattern)| !pattern.contains('{'));
    let with_parameters = ROUTES.iter().filter(|(_, pattern)| pattern.contains('{'));
    fixed
        .chain(with_parameters)
        .find(|(_, pattern)| matches(pattern))
        .map(|&(name, _)| name)
}

/// The first locale of [`LOCALES`] that `Accept-Language` names (in the header's order, ignoring weights), else the
/// default.
pub fn negotiate_locale(accept_language: Option<&str>) -> &'static str {
    accept_language
        .into_iter()
        .flat_map(|header| header.split(','))
        .filter_map(|range| range.split(';').next()?.trim().split('-').next())
        .find_map(|language| {
            LOCALES
                .iter()
                .find(|locale| locale.eq_ignore_ascii_case(language))
        })
        .copied()
        .unwrap_or(LOCALES[0])
}

/// The message catalogue: (locale, id, message). Arguments replace their keys (`%name%`), as Symfony's translator
/// does with `strtr()`.
const MESSAGES: &[(&str, &str, &str)] = &[
    ("en", "nav.home", "Home"),
    ("lt", "nav.home", "Pradžia"),
    ("en", "nav.items", "Items"),
    ("lt", "nav.items", "Prekės"),
    ("en", "nav.guestbook", "Guestbook"),
    ("lt", "nav.guestbook", "Svečių knyga"),
    ("en", "nav.signed_in_as", "Signed in as %name%"),
    ("lt", "nav.signed_in_as", "Prisijungęs: %name%"),
    ("en", "nav.anonymous", "Not signed in"),
    ("lt", "nav.anonymous", "Neprisijungęs"),
    ("en", "home.title", "Twig templates on Rust"),
    ("lt", "home.title", "Twig šablonai su Rust"),
    ("en", "items.title", "Items"),
    ("lt", "items.title", "Prekės"),
    ("en", "items.search", "Search"),
    ("lt", "items.search", "Ieškoti"),
    ("en", "items.none", "Nothing matches \"%query%\"."),
    ("lt", "items.none", "Nieko nerasta pagal „%query%“."),
    ("en", "items.count", "%count% item(s)"),
    ("lt", "items.count", "Prekių: %count%"),
    ("en", "guestbook.title", "Guestbook"),
    ("lt", "guestbook.title", "Svečių knyga"),
    ("en", "guestbook.name", "Name"),
    ("lt", "guestbook.name", "Vardas"),
    ("en", "guestbook.message", "Message"),
    ("lt", "guestbook.message", "Žinutė"),
    ("en", "guestbook.submit", "Sign"),
    ("lt", "guestbook.submit", "Pasirašyti"),
    ("en", "guestbook.empty", "No entries yet."),
    ("lt", "guestbook.empty", "Įrašų dar nėra."),
    ("en", "guestbook.thanks", "Thanks for signing, %name%!"),
    ("lt", "guestbook.thanks", "Ačiū, kad pasirašėte, %name%!"),
    ("en", "form.required", "This value should not be blank."),
    ("lt", "form.required", "Ši reikšmė neturi būti tuščia."),
    ("en", "form.too_long", "This value is too long."),
    ("lt", "form.too_long", "Ši reikšmė per ilga."),
    (
        "en",
        "form.csrf_invalid",
        "The CSRF token is invalid. Please try to resubmit the form.",
    ),
    (
        "lt",
        "form.csrf_invalid",
        "Neteisingas CSRF raktas. Pateikite formą dar kartą.",
    ),
    (
        "en",
        "error.not_found",
        "The page you are looking for does not exist.",
    ),
    ("lt", "error.not_found", "Tokio puslapio nėra."),
    ("en", "error.server", "Something went wrong on our side."),
    ("lt", "error.server", "Mūsų pusėje įvyko klaida."),
    ("en", "email.greeting", "Hello %name%,"),
    ("lt", "email.greeting", "Sveiki, %name%,"),
    ("en", "footer.rendered_by", "Rendered by %engine%."),
    ("lt", "footer.rendered_by", "Sugeneravo %engine%."),
];

/// Translates a message id: the catalogue's message for the locale (the id itself when there is none), with the
/// arguments replaced.
///
/// # Errors
///
/// PHP's error for an argument that does not convert to a string.
pub fn translate(
    locale: &str,
    id: &str,
    arguments: &Array,
    diag: &mut dyn Diagnostics,
) -> PhpResult<String> {
    let message = MESSAGES
        .iter()
        .find(|(l, i, _)| *l == locale && *i == id)
        .map_or(id, |&(_, _, message)| message);
    let mut replacements = Vec::new();
    for (key, value) in arguments.iter() {
        replacements.push((
            key.to_string(),
            convert::to_string(value, diag)?.to_string(),
        ));
    }
    Ok(strtr(message, &replacements))
}

/// PHP's `strtr($text, $replacements)`: the longest key first at each position, replaced text is not searched again.
fn strtr(text: &str, replacements: &[(String, String)]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < text.len() {
        let best = replacements
            .iter()
            .filter(|(key, _)| !key.is_empty() && text[i..].starts_with(key.as_str()))
            .max_by_key(|(key, _)| key.len());
        match best {
            Some((key, value)) => {
                out.push_str(value);
                i += key.len();
            }
            None => {
                let c = text[i..].chars().next().expect("i is a char boundary");
                out.push(c);
                i += c.len_utf8();
            }
        }
    }
    out
}

/// The class of [`AppVariable`]: Symfony's `AppVariable` getters (`app.user` calls `getUser()`, ...).
static APP_VARIABLE: LazyLock<ClassRef> = LazyLock::new(|| {
    ClassBuilder::class("App\\AppVariable")
        .method("getUser")
        .method("getRequest")
        .method("getFlashes")
        .method("getDebug")
        .method("getEnvironment")
        .method("getLocale")
        .method("getCurrent_route")
        .build()
});

/// Symfony's `app` variable for one request: `app.user`, `app.request` (`pathInfo`, `method`, `locale`,
/// `schemeAndHttpHost`, `requestUri`, `query.get(...)`), `app.flashes(types = null)`, `app.debug`,
/// `app.environment`, `app.locale` and `app.current_route`. Reading flashes removes them from the session.
///
/// It is a per-render global ([`Site::render`](crate::Site::render)), so it reaches macros too, and the helpers
/// that need the request find it in their context ([`AppVariable::of`]).
pub struct AppVariable {
    request: RequestContext,
    sessions: Arc<Sessions>,
    debug: bool,
}

impl AppVariable {
    /// The `app` variable of `request`, as a PHP object.
    pub fn object(sessions: &Arc<Sessions>, request: &RequestContext, debug: bool) -> ObjectRef {
        ObjectRef::new(AppVariable {
            request: request.clone(),
            sessions: Arc::clone(sessions),
            debug,
        })
    }

    /// The request of the `app` variable of a template context.
    ///
    /// # Errors
    ///
    /// A `LogicException` when the context has no `app` variable (a render through the `Environment` instead of
    /// the `Site`).
    pub fn of(context: &Array, helper: &str) -> Result<RequestContext, PhpError> {
        match context.get_str(b"app") {
            Some(Value::Object(app)) => app.downcast_ref::<AppVariable>(),
            _ => None,
        }
        .map(|app| app.request.clone())
        .ok_or_else(|| {
            PhpError::new(
                ThrowableClass::LogicException,
                format!("{helper}() needs the request: render with Site::render."),
            )
        })
    }

    /// `getFlashes($types = null)`: all flashes by type, the flashes of the types of an array by type, or the
    /// messages of one type.
    fn flashes(&self, types: &Value, diag: &mut dyn Diagnostics) -> PhpResult<Value> {
        let session = self.request.session();
        Ok(match types {
            Value::Null => group(self.sessions.take_flashes(session, None)),
            Value::Array(types) => {
                let types = types
                    .iter()
                    .map(|(_, kind)| Ok(convert::to_string(kind, diag)?.to_string()))
                    .collect::<PhpResult<Vec<_>>>()?;
                group(self.sessions.take_flashes(session, Some(&types)))
            }
            kind => {
                let kind = [convert::to_string(kind, diag)?.to_string()];
                let messages = self.sessions.take_flashes(session, Some(&kind));
                Value::from(
                    messages
                        .into_iter()
                        .map(|(_, message)| message)
                        .collect::<Vec<_>>(),
                )
            }
        })
    }
}

/// `getFlashes($types = null)`; the other getters take no parameter.
fn flashes_params() -> Vec<Param> {
    vec![Param::optional("types", Value::Null)]
}

impl Object for AppVariable {
    fn class(&self) -> &ClassRef {
        &APP_VARIABLE
    }

    fn method_params(&self, method: &str) -> Option<MethodParams> {
        Some(MethodParams::user(match method {
            "getflashes" => flashes_params(),
            _ => Vec::new(),
        }))
    }

    fn call(
        &self,
        _this: &ObjectRef,
        method: &str,
        args: CallArgs,
        diag: &mut dyn Diagnostics,
    ) -> PhpResult<Value> {
        let request = &self.request;
        Ok(match method {
            "getuser" => Value::from(
                self.sessions
                    .user(request.session())
                    .map(|name| context! { userIdentifier => name }),
            ),
            "getrequest" => Value::Object(request_object(request)),
            "getflashes" => {
                let args = args.bind(
                    "App\\AppVariable::getFlashes",
                    &flashes_params(),
                    FunctionKind::User,
                )?;
                self.flashes(&args[0], diag)?
            }
            "getdebug" => Value::from(self.debug),
            "getenvironment" => Value::from(if self.debug { "dev" } else { "prod" }),
            "getlocale" => Value::from(request.locale),
            "getcurrent_route" => Value::from(request.route),
            _ => return Err(undefined_method(self.class(), method)),
        })
    }
}

/// Flash messages grouped by type, in the order the types first appear.
fn group(flashes: Vec<(String, String)>) -> Value {
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for (kind, message) in flashes {
        match groups.iter_mut().find(|(k, _)| *k == kind) {
            Some((_, messages)) => messages.push(message),
            None => groups.push((kind, vec![message])),
        }
    }
    Value::from(groups.into_iter().collect::<Array>())
}

/// The `app.request` object.
fn request_object(request: &RequestContext) -> ObjectRef {
    let getter = |value: String| {
        move |_: &ObjectRef, _: &[Value], _: &mut dyn Diagnostics| Ok(value.clone())
    };
    let uri = if request.query.is_empty() {
        request.path.clone()
    } else {
        format!("{}?{}", request.path, request.query)
    };
    ObjectBuilder::new("App\\Request")
        .property("query", parameter_bag(parse_query(&request.query)))
        .method("getPathInfo", [], getter(request.path.clone()))
        .method("getMethod", [], getter(request.method.clone()))
        .method("getLocale", [], getter(request.locale.to_owned()))
        .method("getSchemeAndHttpHost", [], getter(request.base_url.clone()))
        .method("getRequestUri", [], getter(uri))
        .build()
}

/// A read-only `ParameterBag`: `get(key, default = null)`, `has(key)`, `all()`.
fn parameter_bag(parameters: Array) -> ObjectRef {
    let (for_get, for_has) = (parameters.clone(), parameters.clone());
    ObjectBuilder::new("App\\ParameterBag")
        .method("all", [], move |_, _, _| Ok(parameters.clone()))
        .method(
            "get",
            [
                Param::required("key"),
                Param::optional("default", Value::Null),
            ],
            move |_, args, diag| {
                let key = convert::to_string(&args[0], diag)?;
                Ok(for_get
                    .get_str(key.as_bytes())
                    .cloned()
                    .unwrap_or_else(|| args[1].clone()))
            },
        )
        .method("has", [Param::required("key")], move |_, args, diag| {
            let key = convert::to_string(&args[0], diag)?;
            Ok(for_has.get_str(key.as_bytes()).is_some())
        })
        .build()
}

/// The pairs of a query string (`+` and percent-escapes decoded; the last of equal keys wins, as in PHP).
pub fn parse_query(query: &str) -> Array {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(key), percent_decode(value))
        })
        .collect()
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let hex = |byte: u8| char::from(byte).to_digit(16);
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                (Some(high), Some(low)) => {
                    out.push((high * 16 + low) as u8);
                    i += 2;
                }
                _ => out.push(b'%'),
            },
            byte => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_fill_parameters_and_put_the_others_in_the_query() {
        let parameters = context! { id => 3, page => 2, q => "a b&c", empty => None::<String> };
        assert_eq!(
            generate_path("item", &parameters).unwrap(),
            "/items/3?page=2&q=a%20b%26c"
        );
        assert_eq!(generate_path("home", &Array::new()).unwrap(), "/");
        assert_eq!(
            generate_path("item", &Array::new())
                .unwrap_err()
                .message_lossy(),
            "Some mandatory parameters are missing (\"id\") to generate a URL for route \"item\"."
        );
        assert_eq!(
            generate_path("nope", &Array::new())
                .unwrap_err()
                .message_lossy(),
            "Unable to generate a URL for the named route \"nope\" as such route does not exist."
        );
    }

    #[test]
    fn routes_match_fixed_patterns_first() {
        assert_eq!(route_for_path("/"), Some("home"));
        assert_eq!(route_for_path("/items/fragment"), Some("items_fragment"));
        assert_eq!(route_for_path("/items/7"), Some("item"));
        assert_eq!(route_for_path("/items/"), None);
        assert_eq!(route_for_path("/nope"), None);
    }

    #[test]
    fn locales_follow_accept_language() {
        assert_eq!(negotiate_locale(None), "en");
        assert_eq!(negotiate_locale(Some("lt-LT,lt;q=0.9,en;q=0.8")), "lt");
        assert_eq!(negotiate_locale(Some("de, en-GB;q=0.5")), "en");
        assert_eq!(negotiate_locale(Some("de")), "en");
    }

    #[test]
    fn translations_replace_arguments_like_strtr() {
        let arguments = context! { "%name%" => "<Ana>" };
        let mut diag = twig::value::Ignore;
        assert_eq!(
            translate("lt", "guestbook.thanks", &arguments, &mut diag).unwrap(),
            "Ačiū, kad pasirašėte, <Ana>!"
        );
        assert_eq!(
            translate("en", "missing.id", &arguments, &mut diag).unwrap(),
            "missing.id"
        );
        let replacements = [
            ("a".to_owned(), "b".to_owned()),
            ("ab".to_owned(), "x".to_owned()),
        ];
        assert_eq!(strtr("aab", &replacements), "bx");
    }

    #[test]
    fn query_strings_decode() {
        let query = parse_query("q=a+b%26c&x=%E2%82%AC&flag");
        assert_eq!(
            query
                .get_str(b"q")
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .as_deref(),
            Some("a b&c")
        );
        assert_eq!(
            query
                .get_str(b"x")
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .as_deref(),
            Some("€")
        );
        assert_eq!(
            query
                .get_str(b"flag")
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .as_deref(),
            Some("")
        );
    }
}
