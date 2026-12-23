//! The guide: how to use twig-rs, one topic per page. Documentation only; there is no code in this module.
//!
//! The template language itself is [Twig's](https://twig.symfony.com/doc/3.x/): twig-rs renders templates exactly
//! like Twig 3.31.1, so [Twig for Template Designers](https://twig.symfony.com/doc/3.x/templates.html) and the
//! reference pages of its [tags](https://twig.symfony.com/doc/3.x/tags/index.html),
//! [filters](https://twig.symfony.com/doc/3.x/filters/index.html),
//! [functions](https://twig.symfony.com/doc/3.x/functions/index.html) and
//! [tests](https://twig.symfony.com/doc/3.x/tests/index.html) are the syntax documentation of twig-rs. This guide
//! covers the Rust side.
//!
//! **Start here**
//!
//! - [`quick_start`]: environments, options, rendering, and the settings for development.
//! - [`data`]: contexts, the [`context!`](crate::context!) macro, serde, globals.
//! - [`loaders_and_reload`]: templates in memory, on disk and embedded in the binary; reloading edited templates.
//! - [`errors`]: error messages, reports with the template source, PHP warnings.
//!
//! **Templates and data**
//!
//! - [`objects`]: Rust types as PHP objects, with methods (`user.isAdmin`, `article.excerpt(20)`).
//! - [`autoescaping`]: the escaping strategies and safe HTML.
//! - [`sandbox`]: untrusted templates under a security policy.
//!
//! **Extending Twig**
//!
//! - [`extending`]: filters, functions and tests made of Rust closures, extensions, tags and node classes.
//! - [`templates_from_rust`]: loaded templates, blocks, block chains, macros and runtimes from Rust code.
//!
//! **Background**
//!
//! - [`whats_included`]: what "exactly like Twig" covers, and what comes from Symfony or the Twig Extra bundles
//!   instead (`path()`, `asset()`, `|trans`, `dump()`, ...) and how to add it.
//! - [`porting_templates`]: what a template from PHP has to change (the patterns of `matches`), and the `true-twig`
//!   feature.
//! - [`coming_from_php_twig`]: PHP's API next to twig-rs's.
//! - [`coming_from_minijinja_tera`]: how Twig differs from Jinja, and the API next to minijinja's and Tera's.
//! - [`editor_tooling`]: highlighting, completion, formatting and linting with Twig's existing tools.
//! - [`threads`]: one environment for every thread; stack use.
//! - [`how_it_works`]: the pipeline and the modules.

#[doc = include_str!("quick_start.md")]
pub mod quick_start {}

#[doc = include_str!("data.md")]
pub mod data {}

#[doc = include_str!("objects.md")]
pub mod objects {}

#[doc = include_str!("autoescaping.md")]
pub mod autoescaping {}

#[doc = include_str!("extending.md")]
pub mod extending {}

#[doc = include_str!("loaders_and_reload.md")]
pub mod loaders_and_reload {}

#[doc = include_str!("sandbox.md")]
pub mod sandbox {}

#[doc = include_str!("templates_from_rust.md")]
pub mod templates_from_rust {}

#[doc = include_str!("errors.md")]
pub mod errors {}

#[doc = include_str!("threads.md")]
pub mod threads {}

#[doc = include_str!("how_it_works.md")]
pub mod how_it_works {}

#[doc = include_str!("whats_included.md")]
pub mod whats_included {}

#[doc = include_str!("porting_templates.md")]
pub mod porting_templates {}

#[doc = include_str!("coming_from_php_twig.md")]
pub mod coming_from_php_twig {}

#[doc = include_str!("coming_from_minijinja_tera.md")]
pub mod coming_from_minijinja_tera {}

#[doc = include_str!("editor_tooling.md")]
pub mod editor_tooling {}
