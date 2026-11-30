Loaders: templates in memory, on disk, embedded in the binary or from elsewhere, and reloading templates edited on
disk.

# Loaders

A [loader] turns template names into sources. [`ArrayLoader`] holds templates in
memory; [`FilesystemLoader`] reads them from directories, with namespaces
(`@admin/index.html.twig`) and Twig's name normalisation and checks (no name gets out of its directories; see
`examples/filesystem.rs`); [`ChainLoader`] asks several loaders in turn. Other sources
implement [`Loader`]. The environment keeps a compiled template under the loader's cache key, so
a key that changes with the source makes it compile the new source.

# Templates on disk

A [`FilesystemLoader`] searches its directories in order; `add_path` adds a directory to a namespace, whose
templates are named `@namespace/...`, and relative directories are resolved against the root path (the current
directory unless [`with_root_path`](crate::FilesystemLoader::with_root_path) gives one). These are the templates of
`examples/filesystem.rs`:

```
use twig::{Environment, FilesystemLoader, context};

let root = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/templates");
// `login.html.twig` is looked up in `<root>/app`, `@ui/forms.html.twig` in `<root>/ui`
let loader = FilesystemLoader::with_root_path(["app"], root)?;
loader.add_path("ui", "ui")?;
let env = Environment::new(loader);
env.add_global("site", "Example")?;

let html = env.render("login.html.twig", context! { username => "fabien", error => None::<String> })?;
assert!(html.contains(r#"<input type="text" name="username" value="fabien">"#));
let error = env.render("../secrets.txt", context! {}).unwrap_err();
assert_eq!(
    error.to_string(),
    "Looks like you try to load a template outside configured directories (../secrets.txt).",
);
# Ok::<(), twig::Error>(())
```

# Templates in the binary

For a program that deploys as a single file, `include_str!` compiles the templates in and an [`ArrayLoader`] serves
them under the names the templates use, namespaced names included (`examples/embedded.rs`). A common setup reads
templates from disk in development, with [reloading](#reloading-templates), and serves the embedded ones in release
builds:

```
use std::sync::Arc;
use twig::{ArrayLoader, Environment, EnvironmentOptions, FilesystemLoader, Loader, context};

macro_rules! template {
    ($name:literal, $path:literal) => {
        ($name, include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/templates/", $path)))
    };
}

const TEMPLATES: [(&str, &str); 2] = [
    template!("@ui/alert.html.twig", "ui/alert.html.twig"),
    template!("@ui/forms.html.twig", "ui/forms.html.twig"),
];

fn loader() -> twig::Result<Arc<dyn Loader>> {
    if cfg!(debug_assertions) {
        let loader = FilesystemLoader::with_root_path(["app"], concat!(env!("CARGO_MANIFEST_DIR"), "/examples/templates"))?;
        loader.add_path("ui", "ui")?;
        Ok(Arc::new(loader))
    } else {
        Ok(Arc::new(ArrayLoader::new(TEMPLATES)))
    }
}

let options = EnvironmentOptions { debug: cfg!(debug_assertions), ..Default::default() };
let env = Environment::with_shared_loader(loader()?, options);
assert_eq!(
    env.render("@ui/alert.html.twig", context! { type => "info", message => "Saved." })?,
    "<p class=\"alert alert-info\" role=\"alert\">Saved.</p>
",
);
# Ok::<(), twig::Error>(())
```

# Other sources

A database, a CMS or any other store implements [`Loader`]:

```
use std::sync::Arc;
use twig::{Array, ArrayLoader, ChainLoader, Environment, Error, Loader, Result, Source};

/// Templates from a database table, say.
struct Database;

impl Database {
    fn code(&self, name: &str) -> Result<&'static str> {
        match name {
            "db/greeting" => Ok("Hello from the database"),
            _ => Err(Error::loader(format!("Template \"{name}\" is not defined."))),
        }
    }
}

impl Loader for Database {
    fn get_source_context(&self, name: &str) -> Result<Source> {
        Ok(Source::new(self.code(name)?, name))
    }

    fn get_cache_key(&self, name: &str) -> Result<Vec<u8>> {
        Ok(format!("{name}:{}", self.code(name)?).into_bytes())
    }

    fn is_fresh(&self, name: &str, _time: i64) -> Result<bool> {
        self.code(name).map(|_| true)
    }

    fn exists(&self, name: &str) -> bool {
        self.code(name).is_ok()
    }
}

let env = Environment::new(ChainLoader::new([
    Arc::new(ArrayLoader::new([("index", "{% include 'db/greeting' %}.")])) as Arc<dyn Loader>,
    Arc::new(Database),
]));
assert_eq!(env.render("index", Array::new())?, "Hello from the database.");
let error = env.render("missing", Array::new()).unwrap_err();
assert_eq!(error.to_string(), "Template \"missing\" is not defined.");
# Ok::<(), twig::Error>(())
```

# Reloading templates

An environment compiles each template once and keeps it, so in production loading a template costs a lookup. In
development, [`EnvironmentOptions::auto_reload`] (on by default when `debug` is, as in Twig) makes every load of a
template by name ask the loader whether the template changed since it was compiled
([`Loader::is_fresh`]; a `stat` of the file for a `FilesystemLoader`, whose
modification time must be before the time of the compilation) and compile it again if it did. Template objects
that hold on to other templates (the traits of `{% use %}`, a resolved parent) are constructed again when one of
those changed, so an edit of a page, a layout, an include, imported macros, a `use`d or an embedded template shows
on the next render, without restarting the server. Off (the default without `debug`), templates are never checked.
`examples/dev_reload.rs` edits templates in a running program.

```
# fn main() -> twig::Result<()> {
# let dir = std::env::temp_dir().join(format!("twig-rs-guide-reload-{}", std::process::id()));
# std::fs::create_dir_all(&dir).unwrap();
use twig::{Array, Environment, EnvironmentOptions, FilesystemLoader};

std::fs::write(dir.join("page.twig"), "{% include 'header.twig' %} v1").unwrap();
std::fs::write(dir.join("header.twig"), "<h1>Site</h1>").unwrap();
let loader = FilesystemLoader::new([dir.to_string_lossy().into_owned()])?;
let env = Environment::with_options(
    loader,
    EnvironmentOptions { debug: cfg!(debug_assertions), auto_reload: Some(true), ..Default::default() },
);
assert_eq!(env.render("page.twig", Array::new())?, "<h1>Site</h1> v1");

std::fs::write(dir.join("header.twig"), "<h1>New site</h1>").unwrap();
assert_eq!(env.render("page.twig", Array::new())?, "<h1>New site</h1> v1");
# std::fs::remove_dir_all(&dir).unwrap();
# Ok(())
# }
```

What to know:

- The check costs a call of the loader per template load (an include in a loop asks every time), a template is
  compiled again only when its code changed, and the old compiled code is freed when no template object uses it
  any more.
- A [`TemplateWrapper`] the host keeps (from [`Environment::load`]) keeps the template it was loaded with; load
  templates by name for each render to see edits.
- A `FilesystemLoader` remembers the paths it found and the names it did not find for as long as it lives, as one
  Twig loader object does: a template created after a render failed with `Template "x" is not defined.` is found
  once a path is added or the paths are set again
  ([`FilesystemLoader::add_path`](crate::loader::FilesystemLoader::add_path),
  [`set_paths`](crate::loader::FilesystemLoader::set_paths)), or with a new environment. A deleted template keeps its
  path: loading it fails with the warning of `filemtime()` (as an error).
- Other loaders reload when their [`is_fresh`](crate::loader::Loader::is_fresh) says so; an
  [`ArrayLoader`] changed with `set_template` always gives the new code, because its cache key
  holds the code, and `auto_reload` makes template objects holding on to the old template follow.

[`ArrayLoader`]: crate::ArrayLoader
[`ChainLoader`]: crate::ChainLoader
[`Environment::load`]: crate::Environment::load
[`EnvironmentOptions::auto_reload`]: crate::EnvironmentOptions::auto_reload
[`FilesystemLoader`]: crate::FilesystemLoader
[`Loader::is_fresh`]: crate::Loader::is_fresh
[`Loader`]: crate::Loader
[`TemplateWrapper`]: crate::TemplateWrapper
[loader]: crate::loader
