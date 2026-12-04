Templates from Rust: loaded templates, per-render globals, blocks, block chains, macros, attribute access, runtimes.

Beyond rendering, the host API offers what the public PHP classes of Twig offer:

- **Loaded templates.** [`Environment::load`] and the render methods take a name or a [`TemplateWrapper`] (Twig's
  `string|TemplateWrapper`); a wrapper loaded by another environment is refused with Twig's error
  ([`TemplateWrapper::unwrap`], [`TemplateWrapper::is_owned_by`]).
- **Per-render globals.** [`TemplateWrapper::with_globals`] renders with globals of that render set over the
  environment's (the request of a web app): they reach everything the environment's globals reach, macros
  included, and the context wins over them (see [globals](crate::guide::data#globals)).
- **Blocks.** A wrapper renders, displays and streams single blocks and lists them; a
  [`BlockChain`](crate::runtime::BlockChain) composes the blocks of several templates and of their parents (Twig 3.31's
  `Twig\BlockChain`, the base of form themes), as in the example below.
- **Macros.** [`TemplateWrapper::macro_namespace`] gives the macros of a template as a
  [`MacroNamespace`](crate::runtime::MacroNamespace), whose `call()` and `has()` are what `forms.input(...)` and
  `forms.input is defined` compile to; a [`TwigMacro`](crate::runtime::TwigMacro) is a macro made of a Rust closure,
  with Twig's lenient handling of its arguments.
- **Attribute access and the core helpers.**
  [`CoreExtension::get_attribute`](crate::extension::CoreExtension::get_attribute) reads `object.item` (or calls
  `object.item(...)`) exactly as a template does, and the static helpers of Twig's `CoreExtension` that the core
  filters, functions and tests run (`cycle()`, `random()`, `include()`, ...) are functions of
  [`CoreExtension`](crate::extension::CoreExtension) too.
- **Runtimes created when needed.** A filter, function or test implemented by a runtime class gets its runtime
  object from [`Environment::runtime`]; [`Environment::add_runtime_loader`] with a
  [`FactoryRuntimeLoader`](crate::runtime::FactoryRuntimeLoader) creates it the first time a template needs it (Twig's
  runtime loaders), [`Environment::add_runtime`] registers one created beforehand.
- **Long-running processes.** [`Environment::reset_globals`] makes the environment ask the extensions for their
  globals again (between two requests, say), and [`Environment::is_template_fresh`] tells whether a template
  compiled at a given time is still fresh (Twig's `auto_reload` check: the loader's
  [`is_fresh`](crate::loader::Loader::is_fresh), which [reloading templates](crate::guide::loaders_and_reload#reloading-templates) asks on every load).

```
use twig::runtime::BlockChain;
use twig::{ArrayLoader, Array, Environment, context};

let env = Environment::new(ArrayLoader::new([
    (
        "form_layout",
        "{% block form_row %}<div>{{ block('form_label') }}{{ block('form_widget') }}</div>{% endblock %}\
         {% block form_label %}<label>{{ label }}</label>{% endblock %}\
         {% block form_widget %}<input name=\"{{ name }}\">{% endblock %}",
    ),
    ("theme", "{% block form_label %}<label class=\"big\">{{ label|upper }}</label>{% endblock %}"),
]));
// the theme comes first: its blocks override those of the layout, also inside the layout's blocks
let chain = BlockChain::new(&env, ["theme", "form_layout"], Array::new())?;
assert_eq!(chain.block_names(Array::new())?, ["form_label", "form_row", "form_widget"]);
assert_eq!(
    chain.render_block("form_row", context! { label => "Name", name => "name" })?,
    "<div><label class=\"big\">NAME</label><input name=\"name\"></div>",
);
# Ok::<(), twig::Error>(())
```

[`Environment::add_runtime_loader`]: crate::Environment::add_runtime_loader
[`Environment::add_runtime`]: crate::Environment::add_runtime
[`Environment::is_template_fresh`]: crate::Environment::is_template_fresh
[`Environment::load`]: crate::Environment::load
[`Environment::reset_globals`]: crate::Environment::reset_globals
[`Environment::runtime`]: crate::Environment::runtime
[`TemplateWrapper::is_owned_by`]: crate::TemplateWrapper::is_owned_by
[`TemplateWrapper::macro_namespace`]: crate::TemplateWrapper::macro_namespace
[`TemplateWrapper::unwrap`]: crate::TemplateWrapper::unwrap
[`TemplateWrapper::with_globals`]: crate::TemplateWrapper::with_globals
[`TemplateWrapper`]: crate::TemplateWrapper
