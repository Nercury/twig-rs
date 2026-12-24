# Native stack use

(Written when the value model, the date code and PCRE2's wrapper were crates of their own: `twig-value` is `src/value` since
2026-12-24, `twig-timelib` `src/timelib`, `twig-pcre` `src/pcre`, `twig_unicode` `src/unicode`.)

A Rust stack overflow aborts the whole process, and the sandbox renders untrusted templates: every recursion whose
depth a template, its data or the host decides must not run out of stack. This note records what each recursion
costs per level, how twig-rs makes the depth independent of the thread's stack (`twig_value::stack`, see
`plans/engine.md`, "Native stack"), and what PHP does at the same depths (the limits twig-rs reproduces or adds are in
`reference/deviations.md`: "Stack limits", "Template nesting", "Recursion depth").

## Method

`research/stack-probe/` is a small program outside the workspace (it reads the painted stack with `unsafe`): it runs a
workload on a thread with a large stack, paints 192 MiB below the stack pointer with a pattern first, and reports the
deepest byte the workload overwrote. The cost per level is the difference between two depths divided by the
difference of the depths (`measure.py`), so the constant part (the render, the environment) cancels out. Measured on
Windows x64 (rustc 1.100.0), release (`opt-level = 3`) and debug builds, on 2026-11-27: "before" is 37c786a, "after"
the stack growth. On the large thread the stack never runs low, so "after" shows the cost of a level with its checks,
not the segments.

## Bytes per level

| recursion | release before | release after | debug before | debug after |
|---|---:|---:|---:|---:|
| parser: nested parentheses | 1,599 | 1,728 | 5,952 | 6,304 |
| parser: nested sequences `[[...]]` | 2,064 | 2,160 | 4,608 | 4,960 |
| parser: chained `not` | 1,166 | 1,262 | 3,296 | 3,644 |
| parser: nested `if` | 2,478 | 2,574 | 10,160 | 10,400 |
| parser: nested `for` | 2,704 | 2,800 | 11,888 | 12,128 |
| parser: chains of `~`, filters, attributes (built in a loop) | 0 | 0 | 0 | 0 |
| node visitors: a level of an expression | 512 | 528 | 2,336 | 2,672 |
| node visitors: a nested `if` or `for` | 1,024 | 1,056 | 4,672 | 5,344 |
| code generator: `~` chain | 1,072 | 1,024 | 5,360 | 5,630 |
| code generator: filter chain | 1,246 | 1,182 | 3,408 | 3,680 |
| code generator: attribute chain | 638 | 558 | 3,165 | 3,436 |
| code generator: nested `if` or `for` | 560 | 576 | 3,088 to 3,456 | 3,360 to 3,728 |
| drop of the tree: a level of an expression | 143 | 208 | 304 | 304 |
| drop of the tree: a nested `if` or `for` | 336 | 416 | 832 | 832 |
| macro calling itself (`_self.r(n - 1)`) | 2,128 | 2,192 | 5,040 | 5,472 |
| macro through `map` and an arrow function (two units) | 7,520 | 7,728 | 19,840 | 20,704 |
| `include` of itself | 1,760 | 1,824 | 4,144 | 4,576 |
| `block()` of itself | 1,840 | 1,904 | 4,848 | 5,312 |
| arrow function through `invoke` | 3,908 | 4,066 | 10,416 | 10,848 |
| drop of nested arrays (while 256 KiB are left; in a loop below) | 111 | 255 | 944 | 944 |
| loose comparison of nested arrays (`==`, `sort`, `in`) | 656 | 384 | 4,720 | 1,728 |
| identity of nested arrays (`===`, `same as`) | 80 | 96 | 848 | 1,056 |
| `var_dump` (`dump()`) | 576 | 560 | 2,032 | 2,480 |
| `var_export` | 400 | 432 | 1,136 | 1,488 |
| `print_r` | 512 | 544 | 2,720 | 3,072 |
| `http_build_query` (`url_encode`) | 592 | 832 | 2,144 | 2,896 |
| `json_encode` (an explicit stack since 0.2) | 0 | 0 | 0 | 0 |
| `Debug` of nested arrays | 480 | 480 | 1,200 | 1,408 |
| serde `to_value` of nested sequences | 240 | 272 | 1,648 | 1,904 |

Before, every level used the thread's own stack: a thread of 1 MiB (the Windows main thread) overflowed after about
980 operands of a `~` chain in release builds (190 in debug builds), 140 levels of macro recursion through `map` (50
in debug builds, so the default `max_depth` of 200 did not protect it), and comparing, dumping or dropping arrays
nested a few thousand levels deep (dropping took 111 bytes per level: about 9,000 levels in release builds). The
parser's limit of 128 nested levels stopped nested tags in release builds, but debug builds overflowed at about 100
nested `if` tags.

After, a level costs about the same (the checks add a frame: up to 10% for the VM, more for the drop of the tree in
release builds), but each level runs through `twig_value::stack::ensure_sufficient_stack`: when less than 256 KiB of the
current stack is left, the level moves to a new segment of 1 MiB allocated on the heap, so the depth is bounded by
memory and by the limits below, not by the thread. Syntax trees are freed in place while 256 KiB of stack are left
and the rest of a subtree on a segment below that; nested arrays are freed recursively while 256 KiB are left and in
a loop below that (no more stack at all); the comparison of nested arrays goes from one level to the next without
`zend_compare()`'s large frame.

The largest step between two checks is a level of nested `for` tags in the parser (12 KiB in debug builds) and a unit
of the VM (about 10 KiB); PCRE2's compiler, the deepest single step (up to 384 KiB for 250 nested groups), checks for
512 KiB of its own. The operations a template runs between two checks take much less than the red zone of 256 KiB
(the `leaf:*` workloads, a whole render each): parsing a date 81 KiB in debug builds (12 KiB in release builds),
`sort` with an arrow function 47 KiB, `convert_encoding`, `format`, the escapers, `json_encode`, `dump`, `matches`
20 to 31 KiB. Host code called back from a recursion (filters, functions, object methods) runs with at least about
200 KiB.

A check costs 0.2 ns on its fast path in a call that does nothing else, 0.7 ns per level of a recursion (release
build, pinned to a Zen 5 core): the address of a local against the range of the stack known to have room, which the
check keeps in a thread-local of its own crate. The first version read twig-value's thread-local from the engine,
which on Windows is a call (5 ns per check), and remembered the stack only up to the probe of its slow path, below
the caller's, so that a check repeated at the same depth (siblings in the visitors, every unit of a loop of macro
calls) took the slow path every time (in the A/B runs of that version, compiling was 2-3% slower and a macro call 4%
slower).

## Speed

`cargo bench` (`compile/*` and `render/*`, release builds), the base commit (37c786a) against the final code: each
binary in a process of its own pinned to one core, the binaries interleaved in a rotating order, 6 rounds per run (1 s
of warm-up, 3 s of measurement each), four compile runs and three render runs. Each run includes a second copy of the
base binary, which shows what the load of other processes and the placement of a binary in memory do to the same
code, and most runs a second copy of the final binary. The ratio is that of criterion's median to the base binary's in
the same round, and the table gives the median of the ratios over all rounds (42 rounds of the final code for
compile, 30 for render; 24 and 18 of the copy of base). Two variants of the final code were measured the same way: the
checks compiled out (`ensure_stack_in()` calling `f`, `has_room_in()` returning `true`; two compile runs, one render
run), and fewer checks (the traverser once for all the children of a node, the leaves of the code generator and of
the PHP model not at all; one compile run):

| benchmark | final | copy of base | checks compiled out | fewer checks |
|---|---:|---:|---:|---:|
| compile/dates | 1.033 | 1.011 | 1.023 | 1.042 |
| compile/escaping | 1.011 | 0.987 | 0.997 | 1.010 |
| compile/filters | 1.026 | 0.993 | 1.010 | 1.022 |
| compile/inheritance | 1.014 | 0.986 | 1.000 | 1.018 |
| compile/loops | 1.031 | 0.997 | 1.013 | 1.023 |
| compile/macros | 1.030 | 0.998 | 1.011 | 1.019 |
| render/dates | 0.999 | 0.997 | 0.980 | |
| render/escaping | 0.980 | 0.975 | 0.978 | |
| render/filters | 1.017 | 1.004 | 1.021 | |
| render/inheritance | 1.012 | 1.004 | 1.000 | |
| render/loops | 1.006 | 0.996 | 1.019 | |
| render/macros | 1.002 | 0.997 | 0.980 | |

Over all rounds, the copy of base differs from base by up to 1.4% (within a run by up to 3%). Rendering shows no
measurable cost: the final code is within 1.3% of the copy of base, and the build without checks is not consistently
faster (from 2% faster to 1.6% slower than the final code in the same run; a render runs few checks: one per unit the
VM runs and one per array freed). Compiling is measurably slower: 1-3.5% slower than base, 2-3.5% slower than the copy
of base. Compiling a scenario's templates runs 450 to 2,200 checks, about 13 per microsecond; the build without checks
gets back about half of the difference. The rest is not attributed: the code around the checks (the wrappers, the
drops, the nesting count of the parser) or its layout. Fewer checks gave nothing measurable: what they save is below
what these runs resolve.

## Segments without a C compiler (2026-12-21)

Until 2026-12-21 the segments came from the `stacker` crate, which the sections above measured. It needs a C
toolchain at build time: `psm`, its stack switching, is an assembly file per architecture assembled by MASM or the C
compiler driver, and `stacker` itself compiles a five-line C file on Windows. The owner wants a default build without
a C compiler (`plans/roadmap.md`, phase 6), so `twig_value::stack` and `twig-pcre` now take their segments from
`corosensei` 0.3.4 (`on_stack()`: stack switching in inline assembly, MIT OR Apache-2.0, Rust 1.59; its build script
probes rustc on ARM and compiles nothing). The lock file lost `stacker`, `psm`, `ar_archive_writer` and `object` and
gained `corosensei`, `scopeguard` and, on Windows, `windows-sys` 0.59 with its import library crates. `cc` is left
in the graph for `twig-pcre` alone.

What changed in the design:

- `stacker` asked the operating system for the bounds of a thread's stack. Std cannot, and asking is foreign
  function calls (`pthread_getattr_np()`, `GetCurrentThreadStackLimits()`), which the workspace forbids outside
  `twig-pcre`. So only a segment counts as stack with room: the first check on a thread's own stack moves to a
  segment and what it calls runs there. A level takes the stack measured above; where it runs differs.
- A thread keeps the segment it used last (`stacker` allocated one each time it grew: 7.5 to 11.3 µs). A switch to
  the kept segment and back takes 21 to 27 ns (the difference of the `identical()` row below).
- A check tells the stack it runs on by its addresses, so the caches (`KnownStack`) are no longer saved and
  restored around a segment; they are forgotten when a segment's memory is freed. A stack that someone else switched
  to is not taken for a segment (a test runs 4 MiB of recursion from a foreign stack of 64 KiB).
- `Environment::compile_source()` enters one segment for the parser, the visitors, the code generator and the drop
  of the tree, each of which would move to it by itself. Without that the compile of `Hello {{ name }}!` took 220 ns
  more than with `stacker`; with it, 110 ns.
- `twig-pcre` compiles every pattern on a 1 MiB segment of its own that the thread keeps, where it checked for
  512 KiB before: it has no access to `twig-value`'s module.

What ran: the project's whole check list on Windows x64 (MSVC, rustc 1.100; 2,253 tests); every test of the workspace
with all features on Linux x86_64 (the `rust:1.100-slim-trixie` image); on aarch64 Linux (cross-compiled in that
image, run under `qemu-aarch64` 10.0) the tests of the module, of `twig-pcre`, `tests/stack.rs` and
`tests/stack_runtime.rs`. A backtrace taken on a segment reaches `main` and a panic unwinds across the switch (Windows
x64, debug and release). Compiled only (`cargo check` of `twig-value` with warnings as errors): with segments i686 and
ARMv7 Linux, RISC-V 64, LoongArch64, macOS on both architectures, 32-bit Windows, FreeBSD and Android; without them
powerpc64le, s390x, wasm32 and Windows on ARM. On s390x under `qemu-s390x`, which has no segments, `twig-pcre`'s
vectors pass and the tests that nest deep abort with a stack overflow, as the limits below say.

Cost, old against new, release builds on Windows x64, each binary in a process of its own, five interleaved runs
pinned to one core, the minimum of each:

| operation | `stacker` | `corosensei` |
|---|---:|---:|
| render `Hello {{ name }}!` | 642 ns | 671 ns |
| render a small `if` with an attribute and a filter | 990 ns | 1,008 ns |
| render 1,000 prints, 1,000 `set`, a loop over 1,000 items, 1,000 macro calls | 11 to 731 µs | within 0.5% |
| compile `Hello {{ name }}!` | 6,151 ns | 6,262 ns |
| compile a small `if`, a `for` | 9.1 and 13.5 µs | within 1.1% |
| compile 1,000 prints, `set` or macro calls | 1.7 to 2.6 ms | within 1% |
| host code on its own stack, not pinned: `identical()` of two arrays of three integers | 9.7 ns | 31 ns |
| host code on its own stack, not pinned: build and drop 1,000 arrays of 8 integers | 344 µs | 352 to 369 µs |

A render pays one switch, about 30 ns; host code that compares, dumps or drops nested values outside a render pays
one per call, and its arrays are freed in the loop where they were freed recursively. Criterion runs that are not
pinned differ by tens of percent between processes on this machine (four Zen 5 and eight Zen 5c cores) and show
nothing.

What it costs besides:

- No stack switching on the targets `corosensei` lacks: wasm32, Windows on ARM (which `stacker` covered through
  fibers) and PowerPC, s390x, MIPS and SPARC (for which `psm` has assembly; `corosensei` has 64-bit PowerPC, but only
  with a nightly compiler). There every level runs where it is, on the thread's stack, and nothing bounded a recursion
  until the change described under "Where the stack cannot grow".
- A host callback runs on what is left of a 1 MiB segment, at least 256 KiB, where it had the rest of the thread's
  stack on a thread with room. The documented guarantee (200 KiB, `ensure_stack()` for more) is unchanged.
- A thread that has checked keeps 1 MiB of address space, of which the pages it touched stay committed.

The alternative not taken: the same segments with the operating system asked for the thread's bounds, as `stacker`
does. Everything then runs on the thread's own stack while that has room, as before, for about 60 lines of `unsafe`
foreign calls per family of operating systems.

**One check (2026-12-24).** Since the value model, the engine and PCRE2's wrapper are one crate, the caches
(`KnownStack`) and PCRE2's own segment are gone: a check reads the thread-local that holds the range of the segment the
thread runs on, which is what the caches copied. PCRE2's compiler asks for 512 KiB like any other step.

**PCRE2's stack (2026-12-25).** 512 KiB were enough for nested parentheses, but the JIT compiler also recurses for each copy
of a counted group: `(*sr:){0,4500}`, 17 characters, took 1.9 MiB and `(?:a?|b?){4900}` 734 KiB. It now gets 384 KiB and 40
bytes for each byte of the compiled pattern (33 were the most measured). Always asking for 4 MiB made a small pattern 45
instead of 3 microseconds to compile. The interpreter's compiler took at most 225 KiB for counted groups and 395 KiB for a
lookbehind over 2,400 groups that call each other.

## Where the stack cannot grow (2026-12-24)

On the targets `corosensei` lacks, recursions end with an error (`plans/engine.md`, "Native stack"). The owner asked for
counters. What is counted is bytes of stack, not levels: a level takes between 96 bytes (`===`, release) and 12 KiB (nested
`for` tags, debug), so one limit in levels would be a hundred times too strict for one recursion or too late for another. The
address of a local gives the bytes; what a thread has left at the first check cannot be asked, so it is taken to be 768 KiB.

Deepest nesting that works on a thread of 1 MiB (x86-64, `--cfg twig_no_stack_switching`):

| | release | debug |
|---|---:|---:|
| nested parentheses / sequences | 300 / 240 | 77 / 97 |
| chained `~` / filters / attributes | 557 / 278 / 557 | 82 / 125 / 130 |
| nested `if` / `for` | 199 / 183 | 47 / 40 |
| nested calls / arrow functions | 220 / 96 | 64 / 33 |
| macro calling itself / through `map` / `include` of itself | 220 / 66 / 268 | 85 / 23 / 101 |
| `==` of nested arrays | 1,357 | 236 |
| `__toString()` chain / `filter` chain over a `Traversable` | 510 / 171 | 138 / 25 |

Templates in the wild nest at most 32 levels. A tree of more than 23 levels rendered by a macro through `map` fails in a
debug build.

On s390x (`qemu-s390x`, debug build, threads of 1 MiB) `tests/stack_limit.rs`, `tests/stack.rs` and
`tests/stack_runtime.rs` passed on 2026-12-24, where the last two overflowed the stack before; the changes after the second
review were only type-checked there. On Linux (x86-64, musl, 2026-12-25) the same tests pass with and without the
`--cfg`. Windows on ARM was only type-checked.

On wasm32 the address of a local is that of the "shadow stack" in the program's memory; the calls and most locals are
on a stack of the engine that runs the program, which it cannot see. Counting addresses alone, Node.js 24 stopped the
program (`Maximum call stack size exceeded`) at 1,000 nested objects in debug builds and 5,000 in release builds. So a
level counts for 1 KiB more, and one of a drop for 3. `research/stack-probe/wasm/sweep.mjs` finds the smallest stack
for calls with which a case is never stopped (target wasm32-wasip1, 2026-12-25): of about 200 kinds of nesting, up to
8,192 levels, the worst takes 617 KiB in a debug build (the drop of host objects that hold others in lists), 293 KiB
in a release build and 376 KiB with `opt-level = "z"`, of the 984 KiB Node.js has. Release builds nest 202 `for` or
`if` tags, 79 macro calls through `map` and 262 includes there, debug builds 63, 77, 38 and 160. On
`wasm32-unknown-unknown` a template cannot be compiled yet: the clock panics (`research/pure-rust.md` §2.3).

## PHP at the same depths

Measured with the oracle (PHP 8.5.13, 8 MiB stack, `zend.max_allowed_stack_size` detected), each case in its own
container where it could crash PHP:

| construct | PHP compiles up to | beyond |
|---|---:|---|
| `x ~ x ~ ...` | 9,965 operands | `ParseError: memory exhausted` (PHP's parser, 10,000 states) |
| `(x ? 1 : 2) ~ ...` | 9,959 operands | same |
| `not not ... x` | 9,962 | same |
| `[[[...1]]]` | 9,963 | same |
| `x.y.y...`, `x\|upper\|upper...` | 1,661 | same |
| nested `if` | 1,662 | same |
| nested `for` | 997 | same |
| nested parentheses, nested `block` tags | 30,000 and more | the generated code does not nest |

| arrays nested `n + 1` deep (built in the template) | PHP finishes up to `n` = | beyond |
|---|---:|---|
| `a == b` | 34,661 | `Error: Maximum call stack size reached during comparison` (wrapped by the template) |
| `a is same as(b)` | 64,970 | same |
| `a\|json_encode(0, 1000000)` | 22,609 | `false` (`JSON_ERROR_DEPTH`); with `JSON_PARTIAL_OUTPUT_ON_ERROR` a `null` in its place |
| `a\|url_encode` | 30,571 | `Error: Maximum call stack size reached.` |
| `var_dump(a)` (`php -r`) | 52,069 | `nesting level too deep` printed for the element |
| freeing `a` | 100,000 | segmentation fault somewhere below 300,000 |

The depths move with what runs below the operation: through `sort` the comparison stops at 34,655, in a macro at
34,676, from `eval()`'d PHP at 34,644. twig-rs throws PHP's errors at the depths of the first column (the top level
of a template); `var_dump`'s depth comes from `php -r`, as Twig's `dump()` buffers gigabytes of output at that depth.
A cycle of parents (`{% extends 'b' %}{% set x = block('nope') is defined %}` in `a`, `{% extends 'a' %}` in `b`)
makes PHP recurse until its memory limit (`Allowed memory size of 268435456 bytes exhausted` with 256M); twig-rs
stops the walk at `max_depth`.

A `__toString()` that returns another `Stringable` object (`function __toString(): string { return $this->inner; }`)
converts it inside its own call (the coercive `string` return type, `zend_verify_weak_scalar_type_hint()`), so a
chain of such objects nests the calls on PHP's C stack. Printed at the top level of a template (`{{ o }}`, with or
without autoescaping, and `{{ 'x' ~ o }}`), the longest chain PHP finishes is 9,451 to 9,454 objects, 9,452 in most
runs (each depth from 9,450 to 9,454 was rendered one to five times; 9,449 in a run whose case text was longer: the
limit moves with the random placement of the stack and with the size of the process's arguments); from `php -r` it
reaches 9,458. The call that hits the limit throws `Error: Maximum call
stack size of 8339456 bytes (zend.max_allowed_stack_size - zend.reserved_stack_size) reached. Infinite recursion?`;
the cast of its object fails, so the return type of the call below fails with `TypeError: W::__toString(): Return
value must be of type string, W returned`, whose previous exception is the one above it, and so on down to the
first call: 9,458 `TypeError`s around the `Error` from `php -r`. The same `TypeError` wraps any exception of the
inner conversion (`RuntimeException: boom` thrown by the inner `__toString()`). twig-rs counts the running
`__toString()` calls in a thread-local and throws PHP's error at the 9,453rd (`object::MAX_TO_STRING_DEPTH` is
9,452), and every call below adds its `TypeError`. Measuring a failing case in Twig costs time quadratic in the depth
(every `TypeError` records the backtrace of its call, and `Error::guess()` walks the traces of all of them: minutes
and gigabytes at this depth), so the bisection ran with `memory_limit` 256M, which turns a failure into a quick
`Allowed memory size ... exhausted` and leaves a success alone.

Compiling deep chains took time quadratic in their depth in twig-rs, before and after the stack growth (the PHP model
folded every operand again at every level), and on a small thread every walk down crossed stack segments: a `~` chain
of 8,000 operands compiled in 0.3 s on a large stack and in 10 s on 1 MiB. The PHP model now keeps what each
expression folds to, and they compile in linear time on any stack (`research/size.md`).
