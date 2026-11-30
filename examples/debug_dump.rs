//! `dump()`: Twig's `DebugExtension`, which Symfony registers in debug mode and twig-rs leaves to the host, as plain
//! Twig does. `{{ dump(value) }}` prints PHP's `var_dump()` of the value, `{{ dump() }}` the whole context, and only
//! when the environment's `debug` option is on: without it, `dump()` prints nothing, as in Twig.
//!
//! ```bash
//! cargo run --example debug_dump
//! ```

use twig::{Array, ArrayLoader, DebugExtension, Environment, EnvironmentOptions, context};

const TEMPLATE: &str = "<h1>{{ title }}</h1>
{{ dump(user) }}
{{ dump(user.roles|length, title) }}
";

fn main() -> twig::Result<()> {
    let templates = || {
        ArrayLoader::new([
            ("page.html.twig", TEMPLATE),
            ("all.html.twig", "{{ dump() }}"),
        ])
    };
    let context = || {
        context! {
            title => "Profile",
            user => context! { name => "fabien", roles => ["ROLE_ADMIN", "ROLE_USER"], active => true, score => 9.5 },
        }
    };

    // Development: `debug` on and the extension registered.
    let env = Environment::with_options(
        templates(),
        EnvironmentOptions {
            debug: true,
            ..Default::default()
        },
    );
    env.add_extension(DebugExtension::new())?;
    println!("=== debug: true");
    print!("{}", env.render("page.html.twig", context())?);
    // without arguments: every variable of the context (the globals included)
    println!("=== dump() of the whole context");
    print!("{}", env.render("all.html.twig", context! { page => 1 })?);

    // Production: the same templates render, and `dump()` prints nothing.
    let env = Environment::new(templates());
    env.add_extension(DebugExtension::new())?;
    println!("=== debug: false");
    print!("{}", env.render("page.html.twig", context())?);

    // Without the extension, `dump` is an unknown function, as in Twig.
    let env = Environment::new(templates());
    if let Err(error) = env.render("page.html.twig", Array::new()) {
        println!("=== without DebugExtension\n{error}");
    }
    Ok(())
}
