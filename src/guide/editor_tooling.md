Editor tooling: highlighting, completion, formatting and linting with the tools Twig already has.

twig-rs templates are Twig templates, so every editor integration, formatter and linter made for Twig works on
them. twig-rs ships none of its own. Name the files `*.twig` (`page.html.twig`, as Symfony does) and the tools
below recognise them without configuration. Twig's own list is the "Third-party Integrations" section of
[Twig for Template Designers](https://twig.symfony.com/doc/3.x/templates.html).

# Editors and language servers

- **PhpStorm** and the other JetBrains IDEs: Twig support is built in.
- **VS Code**: [Twiggy](https://github.com/moetelo/twiggy) (a language server, also for Neovim),
  [Modern Twig](https://marketplace.visualstudio.com/items?itemName=Stanislav.vscode-twig) or
  [Twig Language 2](https://github.com/mblode/vscode-twig-language-2).
- **Any LSP client**: the [Twig Language Server](https://github.com/kaermorchen/twig-language-server).
- **Neovim, Helix, Zed**: [tree-sitter-twig](https://github.com/gbprod/tree-sitter-twig) for highlighting.

Completions that know Symfony (routes, translation keys, form types), such as those of PhpStorm's Symfony plugin
or Twiggy's, read a PHP project and have nothing to read in a Rust one. Highlighting, the syntax checks and
completion of Twig's core tags, filters and functions work anywhere.

# Formatters and linters

- [djLint](https://github.com/djlint/djLint): formatter and linter, `djlint --profile=twig templates/` (also a
  language server).
- [prettier-plugin-twig](https://github.com/zackad/prettier-plugin-twig): Prettier for Twig.
- [ludtwig](https://github.com/MalteJanz/ludtwig): formatter and linter written in Rust, no PHP or Node needed.
- [Twig-CS-Fixer](https://github.com/VincentLanglet/Twig-CS-Fixer) and
  [twigcs](https://github.com/friendsoftwig/twigcs): coding-standard checkers; they need PHP.

# Checking templates in CI

Symfony's `lint:twig` compiles every template and reports the syntax errors. A test does the same for twig-rs:
load each template of the directory and print the [report](crate::guide::errors) of every failure. Loading compiles
a template without rendering it, so data is not needed.

```
use std::path::Path;
use twig::{Environment, FilesystemLoader};

/// The names of the `*.twig` files below `dir`, relative to it.
fn template_names(dir: &Path, prefix: &str, names: &mut Vec<String>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let name = format!("{prefix}{}", path.file_name().unwrap_or_default().to_string_lossy());
        if path.is_dir() {
            template_names(&path, &format!("{name}/"), names)?;
        } else if name.ends_with(".twig") {
            names.push(name);
        }
    }
    Ok(())
}

let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/templates/ui");
let env = Environment::new(FilesystemLoader::new([dir])?);
let mut names = Vec::new();
template_names(Path::new(dir), "", &mut names).expect("the directory is readable");
let failures: Vec<String> = names
    .iter()
    .filter_map(|name| env.load(name.as_str()).err().map(|error| format!("{error:#}")))
    .collect();
assert!(failures.is_empty(), "{}", failures.join("\n\n"));
# Ok::<(), twig::Error>(())
```

A template that calls functions which the program registers at runtime needs them registered on this environment
too (the same setup function as the program's), or it fails with `Unknown "x" function.`
