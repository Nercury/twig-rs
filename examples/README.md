# Examples

Small, complete programs. Each prints what it renders, errors included:

```bash
cargo run --example hello
```

Web framework integrations (axum and others) have their own dependencies, in
[`examples-web/`](../examples-web/README.md).

## Getting started

| Example | What it shows |
|---|---|
| [`hello`](hello.rs) | An `ArrayLoader`, `context!`, template inheritance, a loop and auto-escaping |
| [`filesystem`](filesystem.rs) | Templates on disk ([`templates/`](templates/)): a `FilesystemLoader` with a namespace (`@ui/...`), `include`, `import`, loader errors |
| [`embedded`](embedded.rs) | The same templates embedded with `include_str!` in an `ArrayLoader` |
| [`serde_context`](serde_context.rs) | Template data from serde: structs, `Option`, `Vec`, enums, JSON (default feature `serde`) |
| [`errors`](errors.rs) | A syntax error, a runtime error and a PHP exception: Twig's message (`{e}`), the report with the source lines (`{e:#}`), `kind()`, `class_name()`, `source_excerpt()` |
| [`dev_reload`](dev_reload.rs) | `auto_reload`: edited templates are recompiled on the next render, without a restart |

## Coming from a Symfony application

| Example | What it shows |
|---|---|
| [`symfony_shims`](symfony_shims.rs) | A Symfony template with small Rust versions of Symfony's `path()`, `url()`, `asset()`, `\|trans`, `csrf_token()` and `app` |
| [`debug_dump`](debug_dump.rs) | `dump()`: `DebugExtension` and the `debug` option |

## Extending Twig

| Example | What it shows |
|---|---|
| [`custom_filter`](custom_filter.rs) | Filters made of typed Rust closures (`TwigFilter::typed`): defaults and named arguments, HTML output, the template context, `TwigFilter::from_fn`, argument errors |
| [`host_objects`](host_objects.rs) | Rust types as PHP objects: `Object` implemented by hand, `ObjectBuilder`, getters, `__toString()`, iteration |
| [`extension`](extension.rs) | An `Extension` with filters, a global and an `{% unless %}` tag made of core nodes |
| [`custom_node`](custom_node.rs) | A `{% cache %}` tag with a node class of its own, compiled with `lltl::Compiler` |
| [`sandbox`](sandbox.rs) | Untrusted templates under a strict `SecurityPolicy`, with a host object's allowed methods |

## Internals

| Example | What it shows |
|---|---|
| [`lex_tokens`](lex_tokens.rs) | The token stream of [`templates/fos_login.html.twig`](../templates/fos_login.html.twig) |
| [`parse_nodes`](parse_nodes.rs) | The node tree of a template given on the command line: `cargo run --example parse_nodes -- '{% for user in users %}{{ user.name\|upper }}{% endfor %}'` (no argument: a built-in template) |
