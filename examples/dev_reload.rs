//! Editing templates while the program runs: with `auto_reload` (on by default when `debug` is, as in Twig), every
//! load of a template by name asks the loader whether the file changed since it was compiled, and compiles it again
//! if it did. A development server shows template edits on the next request, without a restart.
//!
//! The example writes templates to a temporary directory, renders, edits the files from code, and renders again.
//!
//! ```bash
//! cargo run --example dev_reload
//! ```

use std::fs;
use std::path::Path;

use twig::{Environment, EnvironmentOptions, FilesystemLoader, context};

fn write(dir: &Path, name: &str, code: &str) {
    fs::write(dir.join(name), code).expect("the temporary directory is writable");
}

fn main() -> twig::Result<()> {
    let dir = std::env::temp_dir().join(format!("twig-rs-dev-reload-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("a temporary directory");
    write(
        &dir,
        "layout.html.twig",
        "<title>{% block title %}{% endblock %}</title>\n{% block body %}{% endblock %}\n",
    );
    write(
        &dir,
        "page.html.twig",
        "{% extends 'layout.html.twig' %}\
         {% block title %}{{ title }}{% endblock %}\
         {% block body %}<p>Version 1 of the page</p>{% endblock %}",
    );

    let env = Environment::with_options(
        FilesystemLoader::new([dir.to_string_lossy().into_owned()])?,
        EnvironmentOptions {
            // A typical development setup: `debug` follows the build profile, and `auto_reload` follows `debug`
            // unless it is set. It is set here so that the example also reloads in a release build.
            debug: cfg!(debug_assertions),
            auto_reload: Some(true),
            strict_variables: true,
            ..Default::default()
        },
    );
    println!("auto_reload: {}", env.is_auto_reload());

    println!(
        "{}",
        env.render("page.html.twig", context! { title => "News" })?
    );

    // Edit the page and its layout: the next render compiles both again.
    write(
        &dir,
        "page.html.twig",
        "{% extends 'layout.html.twig' %}\
         {% block title %}{{ title|upper }}{% endblock %}\
         {% block body %}<p>Version 2 of the page</p>{% endblock %}",
    );
    write(
        &dir,
        "layout.html.twig",
        "<title>{% block title %}{% endblock %} | Example</title>\n{% block body %}{% endblock %}\n",
    );
    println!(
        "{}",
        env.render("page.html.twig", context! { title => "News" })?
    );

    // An edit that breaks the template is reported on the next render; fixing it makes the page render again.
    write(
        &dir,
        "page.html.twig",
        "{% extends 'layout.html.twig' %}{% block title %}{{ title }{% endblock %}",
    );
    if let Err(error) = env.render("page.html.twig", context! { title => "News" }) {
        println!("{error}");
    }
    write(
        &dir,
        "page.html.twig",
        "{% extends 'layout.html.twig' %}{% block title %}Fixed{% endblock %}",
    );
    println!(
        "{}",
        env.render("page.html.twig", context! { title => "News" })?
    );

    fs::remove_dir_all(&dir).expect("the temporary directory can be removed");
    Ok(())
}
