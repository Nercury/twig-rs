//! Twig templates for Rust, rendered exactly like [Twig](https://twig.symfony.com/) 3.31.1 renders them on
//! PHP 8.5.13: the same output and the same error messages, so that templates work copy-pasted from PHP projects.
//!
//! ```
//! use twig::prelude::*;
//!
//! let env = Environment::new(ArrayLoader::new([("hello", "Hello {{ name|upper }}!")]));
//! assert_eq!(env.render("hello", context! { name => "<world>" })?, "Hello &lt;WORLD&gt;!");
//! # Ok::<(), twig::Error>(())
//! ```
//!
//! The template language is Twig's, unchanged: [Twig for Template
//! Designers](https://twig.symfony.com/doc/3.x/templates.html) and Twig's reference pages of
//! [tags](https://twig.symfony.com/doc/3.x/tags/index.html),
//! [filters](https://twig.symfony.com/doc/3.x/filters/index.html),
//! [functions](https://twig.symfony.com/doc/3.x/functions/index.html) and
//! [tests](https://twig.symfony.com/doc/3.x/tests/index.html) document it. These pages document the Rust side.
//!
//! # Guide
//!
//! The [`guide`] module has one page per topic, each with tested examples:
//!
//! - [quick start](guide::quick_start), [template data](guide::data) (`context!`, serde, globals),
//!   [loaders and reloading](guide::loaders_and_reload) (files, embedded templates, editing templates while the
//!   program runs), [errors](guide::errors) (reports with the template source);
//! - [Rust types as objects](guide::objects), [autoescaping](guide::autoescaping), [the sandbox](guide::sandbox);
//! - [extending Twig](guide::extending) (typed filters, functions and tests, extensions, tags, node classes),
//!   [templates from Rust](guide::templates_from_rust) (blocks, block chains, macros);
//! - [what is included](guide::whats_included) (Twig's core, exactly; not Symfony's `path()`, `asset()`, `|trans`
//!   or the Twig Extra filters, and how to add them), [coming from PHP Twig](guide::coming_from_php_twig),
//!   [coming from minijinja or Tera](guide::coming_from_minijinja_tera), [editor tooling](guide::editor_tooling),
//!   [threads](guide::threads), [how it works](guide::how_it_works).
//!
//! The [`examples/`](https://github.com/Nercury/twig-rs/tree/master/examples) directory of the repository has
//! complete programs, indexed in its README (`cargo run --example hello`).
//!
//! # Modules
//!
//! **Everyday API.** The crate root re-exports what most programs use, and [`prelude`] gathers it for a glob import.
//!
//! - [`Environment`] and [`EnvironmentOptions`]: configuration, compiled templates, rendering
//!   ([`runtime`] has the rest: [`TemplateWrapper`], [`Markup`], the sandbox, block chains, macro namespaces).
//! - [`loader`]: [`ArrayLoader`], [`FilesystemLoader`], [`ChainLoader`], the [`Loader`] trait.
//! - [`context!`], [`Array`], [`Value`] and the rest of the PHP value model in [`value`]; `to_context` and `to_value`
//!   for serde data.
//! - [`error`]: [`Error`], [`ErrorKind`], [`SourceExcerpt`].
//!
//! **Extending.** [`extension`]: [`TwigFilter`], [`TwigFunction`], [`TwigTest`], the [`Extension`] trait and Twig's
//! own extensions ([`DebugExtension`], ...). [`token_parser`] and [`ast`] for tags, [`lltl::Compiler`] for node
//! classes, [`escaper`] for escaping strategies, [`deprecation`] for deprecation notices.
//!
//! **Internals.** [`lexer`], [`parser`], [`visitor`] (the node visitors), [`lltl`] (the instruction set),
//! [`vm`] (the virtual machine) and [`source`]: the stages a template goes through, public for tools and for
//! extensions that need them ([how it works](guide::how_it_works)).
//!
//! # Cargo features
//!
//! - `serde` (default): `twig::to_context` and `twig::to_value` make template data of anything that implements
//!   serde's `Serialize`.
//! - `true-twig`: compiles in PCRE2, PHP's regex library, and the charsets other than UTF-8, for environments that ask for it with
//!   `EnvironmentOptions::true_twig()` ([porting templates](guide::porting_templates)). Needs a C compiler.
//!
//! Building needs Rust 1.88 or newer. What does not match PHP, and why, is listed in
//! [`reference/deviations.md`](https://github.com/Nercury/twig-rs/blob/master/reference/deviations.md); any other
//! difference is a bug.

#![cfg_attr(not(feature = "true-twig"), forbid(unsafe_code))]

pub mod ast;
#[allow(dead_code, unused_imports)]
// plans/roadmap.md, phase 6: the code nothing reaches is still to be deleted
mod date;
pub mod deprecation;
pub mod error;
pub mod escaper;
pub mod extension;
pub mod guide;
pub mod lexer;
pub mod lltl;
pub mod loader;
pub mod parser;
#[cfg(feature = "true-twig")]
#[cfg_attr(not(feature = "_internals"), allow(dead_code, unused_imports))]
#[allow(unsafe_code)]
#[deny(unsafe_op_in_unsafe_fn)]
#[warn(missing_docs)]
mod pcre;
pub mod runtime;
pub mod source;
mod stack;
#[cfg_attr(not(feature = "_internals"), allow(dead_code, unused_imports))]
#[warn(missing_docs)]
mod timelib;
pub mod token_parser;
#[cfg_attr(not(feature = "_internals"), allow(dead_code, unused_imports))]
#[warn(missing_docs)]
mod unicode;
pub mod value;
pub mod visitor;
pub mod vm;

pub use error::{Error, ErrorKind, Result, SourceExcerpt};
pub use extension::{
    CallableParameter, DebugExtension, Extension, SandboxExtension, StringLoaderExtension,
    TwigFilter, TwigFunction, TwigTest,
};
pub use loader::{ArrayLoader, ChainLoader, FilesystemLoader, Loader};
pub use runtime::{Environment, EnvironmentOptions, Markup, SecurityPolicy, TemplateWrapper};
pub use source::Source;
pub use value::object::{Object, ObjectBuilder};
#[cfg(feature = "serde")]
pub use value::serde::to_value;
pub use value::{Array, PhpString, Value};

/// The private modules, for this repository's own tests (feature `_internals`). Not an API.
#[cfg(feature = "_internals")]
#[doc(hidden)]
pub mod internals {
    pub mod date {
        pub use crate::date::*;
    }
    #[cfg(feature = "true-twig")]
    pub mod pcre {
        pub use crate::pcre::*;
    }
    pub mod timelib {
        pub use crate::timelib::*;
    }
    pub mod unicode {
        pub use crate::unicode::*;
    }
}

/// The names most programs use: `use twig::prelude::*;`.
///
/// The environment and its options, the loaders, data ([`Array`], [`Value`], [`Markup`], the [`context!`] macro,
/// [`ObjectBuilder`] and the [`Object`] trait), callables ([`TwigFilter`], [`TwigFunction`], [`TwigTest`],
/// [`CallableParameter`], [`Call`](extension::Call)) and the [`Extension`] trait. [`Error`] and [`Result`] stay out,
/// so that they do not shadow a program's own.
///
/// ```
/// use twig::prelude::*;
///
/// let env = Environment::new(ArrayLoader::new([("index", "{{ name|shout }}")]));
/// env.add_filter(TwigFilter::typed("shout", |s: String| s.to_uppercase() + "!"))?;
/// assert_eq!(env.render("index", context! { name => "twig" })?, "TWIG!");
/// # Ok::<(), twig::Error>(())
/// ```
pub mod prelude {
    pub use crate::context;
    pub use crate::extension::Call;
    pub use crate::{
        Array, ArrayLoader, CallableParameter, ChainLoader, Environment, EnvironmentOptions,
        Extension, FilesystemLoader, Markup, Object, ObjectBuilder, TwigFilter, TwigFunction,
        TwigTest, Value,
    };
}

/// Serializes `value` into a template context (feature `serde`, on by default): `value` must serialize to a map, a struct or a
/// sequence; the mapping of the serde data model onto PHP values is in [`value::serde`].
///
/// ```
/// #[derive(serde::Serialize)]
/// struct Page {
///     title: &'static str,
///     tags: Vec<&'static str>,
/// }
///
/// let env = twig::Environment::new(twig::loader::ArrayLoader::new([(
///     "page",
///     "{{ title }}: {{ tags|join(', ') }}",
/// )]));
/// let page = Page { title: "News", tags: vec!["a", "b"] };
/// assert_eq!(env.render("page", twig::to_context(&page)?)?, "News: a, b");
/// # Ok::<(), twig::Error>(())
/// ```
///
/// # Errors
///
/// The [`value::serde::Error`] of the serialization (see [`value::serde::to_array`]) as a `LogicException`
/// ([`ErrorKind::Logic`]).
#[cfg(feature = "serde")]
pub fn to_context<T: ?Sized + value::serde::Serialize>(value: &T) -> Result<Array> {
    Ok(value::serde::to_array(value)?)
}

#[cfg(feature = "serde")]
impl From<value::serde::Error> for Error {
    /// A `LogicException` ([`ErrorKind::Logic`]) with the serialization error's message, which is also its previous
    /// error.
    fn from(error: value::serde::Error) -> Self {
        Error::logic(error.to_string()).with_previous(error)
    }
}

/// Builds a template context: an [`Array`] of `key => value` entries.
///
/// ```
/// use twig::{Value, context};
///
/// let user = context! { name => "Fabien", roles => vec!["admin"] };
/// let title = "Users";
/// let context = context! {
///     title,                  // shorthand for `title => title`
///     users => vec![user],
///     "page-size" => 20,      // a string literal key
///     next => None::<i64>,
/// };
/// assert_eq!(context.len(), 4);
/// assert_eq!(context.get_str(b"page-size"), Some(&Value::Int(20)));
/// ```
///
/// A key is an identifier (also a keyword such as `type` written as the string literal `"type"`), a literal, or a
/// bare identifier that names both the key and the variable holding the value. A value is any expression that
/// converts into a [`Value`] with `From` (see [`value::value`]); a shorthand entry moves its variable. Keys follow
/// PHP's key normalisation (`"1"` becomes the int key `1`), and a repeated key keeps its first position and takes the
/// last value, as in a PHP array literal.
#[macro_export]
macro_rules! context {
    ($($key:tt $(=> $value:expr)?),* $(,)?) => {{
        #[allow(unused_mut)]
        let mut context = $crate::value::Array::new();
        $(
            context.insert($crate::__context_key!($key), $crate::__context_value!($key $(, $value)?));
        )*
        context
    }};
}

/// The key of a [`context!`] entry.
#[doc(hidden)]
#[macro_export]
macro_rules! __context_key {
    ($key:ident) => {
        ::core::stringify!($key)
    };
    ($key:literal) => {
        $key
    };
}

/// The value of a [`context!`] entry: the expression, or the variable a shorthand entry names.
#[doc(hidden)]
#[macro_export]
macro_rules! __context_value {
    ($key:ident) => {
        $crate::value::Value::from($key)
    };
    ($key:tt, $value:expr) => {
        $crate::value::Value::from($value)
    };
}

/// The examples of `README.md`, compiled and run as doctests (with the default features, which the README assumes).
#[cfg(all(doctest, feature = "serde"))]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;

/// Whether these are the unit tests of the published package, which leaves the oracle vectors of `tests/vectors/` out:
/// the tests that read them have nothing to do there. (Cargo puts `Cargo.toml.orig` into every package.)
#[cfg(test)]
pub(crate) fn without_vectors() -> bool {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("Cargo.toml.orig")
        .exists()
}

#[cfg(test)]
mod tests {
    /// One environment (and its lexer) must be usable from many threads.
    #[test]
    fn public_types_are_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<crate::Error>();
        assert_send_sync::<crate::Source>();
        assert_send_sync::<crate::lexer::Lexer>();
        assert_send_sync::<crate::lexer::TokenStream>();
        assert_send_sync::<crate::deprecation::Deprecation>();
        assert_send_sync::<crate::ast::Node>();
        assert_send_sync::<crate::ast::Expr>();
        assert_send_sync::<crate::extension::ExtensionSet>();
        assert_send_sync::<crate::parser::ParseContext>();
        assert_send_sync::<crate::runtime::Environment>();
        assert_send_sync::<crate::runtime::TemplateWrapper>();
        assert_send_sync::<crate::runtime::BlockChain>();
        assert_send_sync::<crate::runtime::MacroNamespace>();
        assert_send_sync::<crate::runtime::TwigMacro>();
        assert_send_sync::<crate::runtime::FactoryRuntimeLoader>();
        assert_send_sync::<crate::runtime::SecurityChecker>();
        assert_send_sync::<crate::lltl::Program>();
        assert_send_sync::<crate::vm::Exception>();
        assert_send_sync::<crate::extension::runtime::CallableRuntime>();
        assert_send_sync::<crate::extension::FilterBuilder>();
        assert_send_sync::<crate::extension::FunctionBuilder>();
        assert_send_sync::<crate::extension::TestBuilder>();
    }
}
