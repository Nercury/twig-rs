The sandbox: templates written by untrusted authors, under a strict security policy.

Templates written by untrusted authors are rendered through a [`Sandbox`](crate::runtime::Sandbox) (Twig 3.29's
`Twig\Sandbox\Sandbox`): an environment dedicated to them and a strict [`SecurityPolicy`]
that allow-lists the tags, filters, functions, tests, methods and properties they may use. Anything else fails
with a sandbox error of its own kind ([`ErrorKind::SecurityNotAllowedFilter`], ...), whose names
[`SecurityError::of`](crate::runtime::SecurityError::of) gives back.

```
use std::sync::Arc;
use twig::runtime::{Sandbox, SecurityPolicy};
use twig::{ArrayLoader, Environment, ErrorKind, context};

let env = Environment::new(ArrayLoader::new([
    ("list", "{% for item in items %}{{ item|upper }} {% endfor %}"),
    ("dump", "{{ items|json_encode }}"),
]));
let policy = SecurityPolicy::new();
policy.set_allowed_tags(["for"]);
// auto-escaping applies the `escape` filter to every printed expression
policy.set_allowed_filters(["escape", "upper"]);
// Twig 4.0's rules, which `Sandbox` requires: nothing is allowed implicitly
policy.set_strict(true);
let sandbox = Sandbox::new(env, Arc::new(policy))?;

assert_eq!(sandbox.render("list", context! { items => ["a", "b"] })?, "A B ");
let error = sandbox.render("dump", context! { items => ["a", "b"] }).unwrap_err();
assert_eq!(error.kind(), ErrorKind::SecurityNotAllowedFilter);
assert_eq!(error.to_string(), "Filter \"json_encode\" is not allowed in \"dump\" at line 1.");
# Ok::<(), twig::Error>(())
```

[Twig's sandbox documentation](https://twig.symfony.com/doc/3.x/sandbox.html) applies, including what the
sandbox does not protect against: the policy limits what templates can reach, not the time and memory they use.
[`runtime::sandbox`] also covers the `SandboxExtension` setup that Twig 3.29 deprecated (`{% sandbox %}`,
`include(..., sandboxed = true)`); `examples/sandbox.rs` adds a host object with allowed methods. Outside
templates, a [`SecurityChecker`](crate::runtime::SecurityChecker) applies a policy to lists of tags, filters, functions
and tests, and to method calls and property reads, with Twig's errors.

[`ErrorKind::SecurityNotAllowedFilter`]: crate::ErrorKind::SecurityNotAllowedFilter
[`SecurityPolicy`]: crate::SecurityPolicy
[`runtime::sandbox`]: crate::runtime::sandbox
