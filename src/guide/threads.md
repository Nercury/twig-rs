Threads: one environment for every thread of a server; stack use.

# Thread safety

[`Environment`] is a cheap handle (`Clone + Send + Sync`): clones share the configuration and the compiled
templates, so one environment serves every thread of a server. Configure it before the first template is loaded:
from then on, extensions, filters, functions, tests, tags and new globals are refused, as in Twig. Values are
`Send + Sync` as well (strings and arrays are reference counted and copied on write).

```
use twig::{ArrayLoader, Environment, context};

let env = Environment::new(ArrayLoader::new([("square", "{{ n * n }}")]));
let workers: Vec<_> = (1..=4)
    .map(|n| {
        let env = env.clone();
        std::thread::spawn(move || env.render("square", context! { n }))
    })
    .collect();
let squares = workers
    .into_iter()
    .map(|worker| worker.join().expect("no panic"))
    .collect::<twig::Result<Vec<_>>>()?;
assert_eq!(squares, ["1", "4", "9", "16"]);
# Ok::<(), twig::Error>(())
```

Where PHP has per-request state, twig-rs keeps it per environment or per thread: `random()` and `shuffle` draw
from a generator per thread, `{% sandbox %}` and `include(..., sandboxed = true)` sandbox the current thread
only, and the date settings (default timezone, clock) belong to the environment.

# Stack use

No template, template data or host data can overflow the thread's stack (an overflow would abort the process):
the parser, the node visitors, the code generator, the template calls of the virtual machine and the algorithms
over nested values run on stack segments of 1 MiB allocated on the heap, and move to the next segment when less
than 256 KiB of the current one is left ([`value::stack`]). A thread keeps the segment it used last. Rendering
works on any thread, whatever the size of its stack: the engine uses a few kilobytes of it. Recursion is bounded
by limits instead: the nesting of templates (10,000 levels, see [`parser::DEFAULT_MAX_NESTING_LEVEL`]), the
nesting of template calls ([`EnvironmentOptions::max_depth`], 200 by default, the renders a host callable starts
from inside a render included; raising it costs memory only, up to about 4 KiB per level in release builds and
10 KiB in debug builds), and, where PHP stops with an error of its own, the depths at which PHP does (a comparison
reaching the 34,662nd level of nested arrays throws `Maximum call stack size reached during comparison`). Filters,
functions, tests and object methods of the host run with at least 200 KiB of stack; one that needs more can call
[`value::stack::ensure_stack`].

The segments need stack switching, which the engine has on x86-64 and x86 (Unix and Windows) and, on Unix, on 64-bit
ARM, 32-bit ARM (not on Apple's systems), RISC-V and LoongArch64. On any other target (wasm32, Windows on ARM, PowerPC,
s390x, MIPS) everything runs on the thread's own stack and deep nesting can overflow it: do not render untrusted
templates or data there.

[`EnvironmentOptions::max_depth`]: crate::EnvironmentOptions::max_depth
[`Environment`]: crate::Environment
[`parser::DEFAULT_MAX_NESTING_LEVEL`]: crate::parser::DEFAULT_MAX_NESTING_LEVEL
[`value::stack::ensure_stack`]: crate::value::stack::ensure_stack
[`value::stack`]: crate::value::stack
