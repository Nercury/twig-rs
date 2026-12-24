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

No template, template data or values the host builds can overflow the thread's stack (an overflow would abort the
process). There are two ways to that, by target. What it does not cover is code of the host that recurses by itself:
callbacks that call each other directly, a handler of [`value::object::Object`] (`count_elements`, `get_iterator`,
`read_property`, `cast`, ...) that calls the same handler of another object, or chains of thousands of classes. The
engine checks between methods (`ObjectRef::invoke_method`) and closures.

## Where the stack grows

These are x86-64 and x86 (Unix and Windows) and, on Unix, 64-bit ARM, 32-bit ARM (not on Apple's systems), RISC-V and
LoongArch64; [`value::stack::GROWS`] is `true` there. The parser, the node visitors, the code generator, the template
calls of the virtual machine and the algorithms over nested values run on stack segments of 1 MiB allocated on the
heap, and move to the next segment when less than 256 KiB of the current one is left ([`value::stack`]). A thread keeps
the segment it used last. Rendering works on any thread, whatever the size of its stack: the engine uses a few
kilobytes of it.

Recursion is bounded by limits instead: the nesting of templates (10,000 levels, see
[`parser::DEFAULT_MAX_NESTING_LEVEL`]), the nesting of template calls ([`EnvironmentOptions::max_depth`], 200 by
default, the renders a host callable starts from inside a render included; raising it costs memory only, up to about
4 KiB per level in release builds and 10 KiB in debug builds), and, where PHP stops with an error of its own, the depths
at which PHP does (a comparison reaching the 34,662nd level of nested arrays throws `Maximum call stack size reached
during comparison`). Filters, functions, tests, closures and object methods of the host run with at least 200 KiB of
stack in a render; one that needs more can call [`value::stack::ensure_stack`].

## Where it cannot grow

The segments need stack switching. On the other targets (wasm32, Windows on ARM, PowerPC, s390x, MIPS) everything runs
on the thread's own stack, and what nests too deep for it ends with an error: `Maximum call stack size reached (twig-rs
limit of targets without stack switching).`, or PHP's own error where PHP has one (comparisons, `url_encode`).
`dump` prints PHP's `nesting level too deep` in place of the deeper elements.

The engine takes a thread to have 768 KiB left when it is called, uses 512 KiB of them for nesting and keeps the rest
for what runs between two levels, host code included: about 250 KiB for functions and methods, 120 KiB for the `Drop`
of a type of the host and for `exists()` of a loader. A thread of 1 MiB has that much unless the host used 256 KiB of
it before. A host that calls the engine with less has to say how much is left (with less than 300 KiB hardly anything
renders), and one with a bigger stack can, to nest deeper:

```
use twig::value::stack::with_stack_size;
# use twig::{Environment, context, loader::ArrayLoader};
# let env = Environment::new(ArrayLoader::new([("index", "Hello {{ name }}!")]));

let page = std::thread::Builder::new()
    .stack_size(16 << 20)
    .spawn(move || with_stack_size(15 << 20, || env.render("index", context! { name => "Ada" })))?
    .join()
    .unwrap()?;
assert_eq!(page, "Hello Ada!");
# Ok::<(), Box<dyn std::error::Error>>(())
```

With 768 KiB, 180 nested `for` tags compile in a release build and 40 in a debug build, 70 and 20 nested `embed` tags,
and a macro calls itself 220 and 85 times (measured on x86-64). Templates in the wild nest at most 32 levels. Patterns
of `matches` nest up to 20 levels instead of 64 (with PCRE2 100 parentheses instead of 250, and it runs without its JIT
compiler). A value nested so deep that it cannot be dropped where it is drops a little later, at the end of the template
call: the `Drop` of a type of the host can run there.

On wasm the calls are on a stack of the engine that runs the program, and locals with an address on the one the
program is linked with (1 MiB unless the linker is told otherwise). The 768 KiB fit both in Node.js, which has 984 KiB
for calls; for an engine with 512 KiB say `with_stack_size(384 << 10, ...)`, and never more than three quarters of the
smaller of the two. A program linked with less than 300 KiB renders hardly anything.

[`EnvironmentOptions::max_depth`]: crate::EnvironmentOptions::max_depth
[`Environment`]: crate::Environment
[`parser::DEFAULT_MAX_NESTING_LEVEL`]: crate::parser::DEFAULT_MAX_NESTING_LEVEL
[`value::object::Object`]: crate::value::object::Object
[`value::stack::ensure_stack`]: crate::value::stack::ensure_stack
[`value::stack::GROWS`]: crate::value::stack::GROWS
[`value::stack`]: crate::value::stack
