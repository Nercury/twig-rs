//! Templates compiled into the binary: `include_str!` puts the files of `examples/templates/` into the executable and
//! an `ArrayLoader` serves them, so a single binary deploys without a template directory. The names are the ones the
//! templates use (`base.html.twig`, `@ui/forms.html.twig`): an `ArrayLoader` takes any string as a name, namespaces
//! included.
//!
//! ```bash
//! cargo run --example embedded
//! ```
//!
//! The `filesystem` example renders the same templates from disk. A common setup is both: a `FilesystemLoader` in
//! development (with `auto_reload`, see the `dev_reload` example) and the embedded templates in release builds.

use twig::{Array, ArrayLoader, Environment, context};

/// The templates, as `(name, code)`: paths are relative to this file.
const TEMPLATES: [(&str, &str); 4] = [
    (
        "base.html.twig",
        include_str!("templates/app/base.html.twig"),
    ),
    (
        "login.html.twig",
        include_str!("templates/app/login.html.twig"),
    ),
    (
        "@ui/alert.html.twig",
        include_str!("templates/ui/alert.html.twig"),
    ),
    (
        "@ui/forms.html.twig",
        include_str!("templates/ui/forms.html.twig"),
    ),
];

fn main() -> twig::Result<()> {
    let env = Environment::new(ArrayLoader::new(TEMPLATES));
    env.add_global("site", "Example")?;

    print!(
        "{}",
        env.render(
            "login.html.twig",
            context! { username => "fabien", error => "Invalid credentials." },
        )?
    );

    // A name the table does not have: the `ArrayLoader`'s error, as in Twig.
    if let Err(error) = env.render("register.html.twig", Array::new()) {
        eprintln!("{}: {error}", error.class_name());
    }
    Ok(())
}
