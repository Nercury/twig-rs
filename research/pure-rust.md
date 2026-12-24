# Native code, a pure-Rust build, and parity that could go

(Paths and crate names are those of 2026-12-17. On 2026-12-24 `crates/twig-value`, `-unicode`, `-timelib`, `-date` and
`-pcre` became the modules `src/value`, `src/unicode`, `src/timelib`, `src/date` and `src/pcre`; PCRE2's sources are in
`vendor/pcre2`.)

Three questions, asked on 2026-12-17 at commit 989859f: what in twig-rs is C or other native code, what a pure-Rust
build would need, and which exactness to PHP's and Twig's internals could be given up to make the codebase simpler.
This note records what was measured. Decisions taken from it move to `plans/`.

## Summary

- **Native code.** Two things in the library's dependency graph are not Rust: the vendored PCRE2 10.44 (114,355 lines
  of C, 60% of it the JIT), which serves only the `matches` operator, and `stacker` with `psm` (one assembly file
  per architecture and a five-line C file on Windows), which grows the native stack. Eleven crates are in the graph
  only because of them. The date parser, the charset converters and the float code are Rust already.
- **Pure Rust.** For the regex engine a route exists since November 2026: pure-Rust ports of PCRE2. The best
  measured one, vendored behind the unchanged front end with its Unicode tables regenerated for 15.0 and one later
  change switched off, agrees with PHP's `pcre.jit=0` recording on every match outcome of the 1,678 recorded cases
  and differs in 28 compile-error messages. It was first released on 2026-11-29, is a port of a newer PCRE2, and
  needs Rust 1.97 unless patched at seven sites. Translating patterns for another regex dialect is more work than it
  looks and fails silently. Stack growth is the harder half: removing it means giving up a guarantee, that no
  template or data can abort the process on any thread.
- **Parity.** Of about 108,500 hand-written lines in the seven library crates, about 5,000 are reached by no template
  and no engine code, about 7,800 reproduce artefacts of PHP's implementation (4,400 of them the optional
  `twig-iconv` crate), and about 700 reproduce diagnostic detail. Legacy charsets are the one large feature with
  almost no measured use, and they are mostly generated tables (2,600 hand-written lines, 24,400 generated). The
  float `pow`, PHP's sort and rounding and the date parser change output for realistic input when replaced; the
  timezone database and the case mapping tables would tie output to the release of a dependency or of the compiler.
  They stay.
- **Cheap and independent of every decision:** two re2c settings that take the slowest unit of a debug build from
  about 80 s to under 15 s, and the defects listed in "Found on the way", one of which ended the process and is
  fixed.
- **Suggested order.** Remove `twig-iconv` and the code nothing reaches; fix the scanner's debug build cost; then
  the artefacts of 3.2 as far as the fuzz rules they need are worth it. Swap the regex engine when a wasm32 build
  (the playground of `plans/product.md`) or cross-compilation is wanted, and leave `stacker` in.

## Method

Twelve investigations, one per area, each followed by an adversarial review that reran the measurements and looked
for callers of code called dead; a last pass checked the numbers of this note against both. Where a review
corrected an investigation, the review's number is given.

- Windows x64, rustc 1.100.0 stable, MSVC, 24 logical CPUs, shared with other builds: times move by up to a factor
  of two between runs, counts and sizes do not.
- **Levels of "pure Rust":** L1, no C or assembly compiled by any build script in the normal and build graph of
  `twig`, so no C toolchain; L2, no foreign functions beyond what std calls itself; L3, builds and runs on
  `wasm32-unknown-unknown`.
- **Tiers of exactness:** A, output bytes and Twig-level errors for realistic templates and data; B, diagnostic
  detail (lines in edge cases, PHP warning texts, wording of errors for mistakes); C, artefacts of PHP's
  implementation (limits, JIT behaviour, internal object state, behaviour only PHP host code could set up).
- **Usage corpus:** 14,122 templates (2,469,209 expression tokens) of 55 public projects, cloned on 2026-12-17,
  tokenised by a port of Twig's lexer that agrees with twig-rs's lexer on all 15,108 files both accept. It is
  framework and CMS code: the absence of a feature there is weaker evidence than its presence, and deployment
  settings and templates held in databases are invisible to it.
- Lines are `wc -l` of tracked `.rs` files outside `tests/` directories: 211,118 in the seven library crates, of
  which 102,567 are generated code and tables (the largest: the date scanners 55,249, charset tables 26,854,
  Unicode tables 5,474, the constant and class tables 5,419).

## 1. What is native today

| what | native code | serves | replaced by |
|---|---|---|---|
| `twig-pcre` | PCRE2 10.44 and sljit as bundled with PHP: 60 `.c` and 11 `.h` files, 114,355 lines (sljit 51,038; with PCRE2's own JIT files the JIT is 69,153), 28 translation units compiled with `cc` on every target; 27 foreign functions, the workspace's only `unsafe` (32 blocks, 6 `unsafe impl`) | the `matches` operator at run time (`src/runtime/core.rs:264`) and the check of a constant pattern at parse time (`src/runtime/regex.rs:15`) | section 2.1 |
| `stacker` 0.1.25 | a five-line C file on Windows; fibers there, `mmap` and `pthread` elsewhere, through `libc` or `windows-sys` | `twig_value::stack` (84 call sites in 31 files) and two calls in `twig-pcre`, around `pcre2_compile()` and `pcre2_jit_compile()` | section 2.2 |
| `psm` 0.1.32 | one assembly file per architecture, assembled by MASM or the C compiler driver; a prebuilt object on wasm32 | `stacker` | with `stacker` |
| std | `fmod`, `round` and `trunc` of the platform C runtime, from five sites, in optimised x86-64 builds | exact operations with one correct result | nothing to do |
| `criterion` 0.8.2 (dev) | `alloca.c` through the `alloca` crate | `cargo test` and `cargo bench` of the workspace | criterion 0.7.0 has no such dependency (not tried), or benches in a package of their own |
| `examples-web` | `zstd-sys` through actix-web's default features | the actix example only | `default-features = false` |

- The crates that are in the graph only because of the first three rows: `stacker`, `psm`, `libc`, `cfg-if`,
  `windows-sys`, `windows-link`, and at build time `cc`, `find-msvc-tools`, `shlex`, `ar_archive_writer`, `object`
  (11 on Windows, 9 elsewhere). Without `stacker` alone 8 go (6 elsewhere); the three `cc` crates stay while
  `twig-pcre` has a build script. What remains is 13 crates without a foreign function, an `asm!` or a `#[link]`.
- A C compiler is needed on every target today. With `CC` pointing at a missing program the build scripts of
  `twig-pcre`, `stacker` and `psm` fail, and `twig` has no feature that leaves `twig-pcre` out. On a native Windows
  or Linux host the tools are usually there, because rustc needs the platform's linker; the cost falls on
  cross-compilation, musl, wasm32, build time and anyone auditing `unsafe` (reasoned, not measured).
- The published `twig-pcre` package is 96.5% C by bytes (3,994,177 bytes in 84 files).
- Not native, although they look it: `twig-timelib` (a Rust port whose scanner re2c generates as Rust; re2c runs in
  a Docker image only to regenerate it), the charset converters and `twig-iconv` (Rust; three tracked `.c` files are
  measurement probes for the oracle image that cargo never compiles), and the float code (`pow`, `fma`, `fmod`,
  `floor`, `ceil`, `trunc` are ports in `crates/twig-value/src/math`).
- Development tools that cargo never runs: the Docker oracle (PHP 8.5), the re2c image, Python (22 files), PHP (130
  files, 113 of them generators of vectors or tables).

## 2. A pure-Rust build

### 2.1 The regex engine behind `matches`

**What the engine needs.** One bit or a message. `core::matches` turns PHP's `preg_match()` result into 0 or 1 or
into `Regexp "..." passed to "matches" failed: ...`; the parse-time check uses the first warning's text. Captures,
offsets, `preg_quote` and most `pcre.*` settings of `twig-pcre` have no caller outside the crate's tests (about 430
lines, 817 of the 3,784 recorded operations per vector set, and all 948 `preg_quote` cases). No pattern of Twig
itself runs through PCRE: the escaper, `spaceless`, character splitting and the lexer are hand-written or use the
`regex` crate. The PHP front end (delimiters, modifiers, their six warnings) is safe Rust already (`preg.rs`). Only
the parse-time check is pluggable today (`extension::RegexValidator`); the run-time operator calls
`twig_pcre::matches` directly.

**What templates use.** In the corpus `matches` occurs 69 times in 38 templates of 13 projects, with 27 distinct
patterns. None uses lookaround, backreferences, Unicode properties, recursion, atomic groups or possessive
quantifiers; the modifiers are `i` (6) and `D` (3). Computed patterns (4 uses, 2 of them built from data) and
private applications are invisible to the scan.

**What the recorded PHP behaviour is.** `crates/twig-pcre/tests/vectors/preg_match.json` holds 1,678 cases recorded
twice, with `pcre.jit=1` (PHP's default) and `pcre.jit=0`. The two recordings differ in 39 cases, all limits,
`(*NOTEMPTY)` and JIT allocation: PHP is not one behaviour here.

| route | measured | loses | cost |
|---|---|---|---|
| a pure-Rust port of PCRE2 behind the existing `pcre2` module, as published | `pcre2-oxide` 0.1.4 with a 202-line adapter and `preg.rs` unchanged: 1,646 of 1,678 `pcre.jit=0` cases; the limits group 34 of 34; the upstream `matches` fixtures pass, `(*LIMIT_MATCH=1)` included. Against C PCRE2 10.50 it differs on none of more than 10 million fuzzed patterns | the 39 JIT cases (tier C); 27 compile-error offsets and one text (tier B); `\p{Lu}`, `\p{Ll}` and `\p{Lt}` under `i` match every cased letter, a change of 10.45, and script names follow Unicode 17 (tier A, see below) | a port of 10.50, first released 2026-11-29, one author, 202 downloads, declared Rust 1.97 (8 errors at 7 sites on 1.88) |
| the same, vendored, with its tables regenerated from 10.44's Unicode 15.0 data by the port's own generator and that 10.45 change switched off (two conditions) | 1,650 of 1,678 `pcre.jit=0` cases: the 28 failures are all compile-error messages (27 offsets, 24 of them shifted by one; 1 text) and no match outcome differs. In 1.4 million fuzzed evaluations against the C 10.44 under default limits, what is left are bugs of 10.44 itself (auto-possessification: `/^\P{N}+\P{L}$/` on `ab!` is no match in PHP), `(*ACCEPT)` inside assertions, and limit points under very small limits | the 39 JIT cases; the 28 messages; those bugs; `\x` without digits becomes an error | 38,746 non-test lines for the interpreter path to own, against 114,355 of vendored C. Its compiler still needs 128 to 192 KiB of stack for 250 nested groups, so the guard around compiling stays. 1.0 to 1.7 times the C interpreter's time on a heavy-backtracking benchmark |
| the same with `hc-pcre` | 1.8.0: 96.6% of the 523 cases where PHP answers match or no match, no pattern refused, 67 of 109 compile-error texts, 19 of 54 limit errors; fails `matches_error_execution.test` | as the first row | first released 2026-12-15, 2.0.0 three days later; builds on 1.88; patterns must be `&str` |
| translate patterns for `fancy-regex` or `regex` | with a 1,422-line translator: 84.7% and 76.9% of those 523 cases, and all 22 third-party patterns tried (968 cases). On 106 hand-written realistic patterns: right on every subject for 101 and 95, with 2 and 16 silently wrong results. With a 30-line shim: 66 and 62 of the 106, with 313 and 255 silently wrong results | PCRE-only constructs (tier A for a template that uses one), every PCRE error text, all limits; see below for what stays wrong | a PCRE syntax parser, about 20 rule classes, a pattern cache and a size policy |
| port the 10.44 interpreter by hand | not done: 37,884 lines of C with its headers (25,970 without blanks and comments), about 3,000 of them macros | the 39 JIT cases only | weeks; the vendored port with targeted back-ports makes it unnecessary |
| drop the JIT, keep the C | works today: `cargo test -p twig-pcre --no-default-features` passes, and all 1,774 tests of `twig` and `twig-pcre` pass with the feature off | the 39 JIT cases | a manifest change; no step toward L1 |

Unicode is why "vendored" matters. Every Rust engine ships tables newer than PCRE2 10.44's 15.0, and Unicode 16 and
17 changed the script extensions of about a hundred characters that already existed (the combining accents, the
middle dot of Catalan, the Ukrainian apostrophe U+02BC). With them `'Col·lecció' matches '/^[\p{Latin}\s-]+$/u'`, a
decomposed `'José'` against `\p{Latin}` and `'мʼясо'` against `\p{Cyrillic}` are true where PHP says false. A copy
whose tables can be regenerated avoids this; a registry dependency has it, and a translator has it unless it emits
the 15.0 ranges itself.

Why translation is the weaker route, from the reviews:

- PCRE's `$` matches before a final newline: `'123\n' matches '/^\d+$/'` is true in PHP. A naive mapping gets 13 of
  the 25 corpus patterns that compile wrong on some subject.
- Two ordinary constructs cannot be expressed in the `regex` crate at all: `\b` and `\B` under `u` (PCRE's word
  class is L, N, Mn, Pc; the crate's is not configurable, and it has no lookaround to rebuild a boundary), and `^`
  under `m` after a newline that ends the subject. Both give a silently wrong 0 or 1.
- An unescaped `{` that starts no quantifier is a literal in PCRE and an error in `regex`: SonataAdminBundle's
  `'/^{{ widget }}/'` stops compiling. PCRE2 10.44 also reads `{,n}` as a quantifier.
- `/^\w{1,255}$/u` exceeds the `regex` crate's compiled-size limit; below the limit, counted Unicode classes take
  25 to 80 ms to compile where PCRE2 takes about 0.1 ms, and 150 to 900 ms with the limit raised.
- `fancy-regex` answers "no match" without an error for recursion deeper than 20 levels, and without its three size
  limits set, two of PCRE2's own test patterns hang or abort the process at compile time.
- A constant pattern is checked at parse time, so a pattern the replacement rejects fails the whole template at
  load, not the one expression at run time.

The JIT by itself:

- It is what makes PHP throw `JIT stack limit exhausted` for a repeated group over about 5,000 to 8,000 iterations
  (`/^(?:\w|\s)+$/` on 10 KB of ordinary text), where the interpreter matches. In the cases found the interpreter
  accepts what PHP rejects, and once the reverse, at the edge of the backtrack limit (`/(?:a|a)+$/`).
- Without it a match is 1.2 to 3 times slower on short patterns (a few hundred nanoseconds) and 3.4 to 13 times on
  megabyte scans (under 4 ms); a pattern compiles about 10 µs faster.
- 53,747 lines of C can be deleted without touching the vendored sources (sljit and two include files); the three
  `pcre2_jit_*.c` files hold stubs the rest calls. About 210 KB of binary go.
- `twig` offers no way to build without the JIT. A host can switch it off at run time, per thread, through
  `twig_pcre::with_thread_state(|p| p.set_jit(false))`: the one `pcre.*` setter worth keeping. It is the remedy
  where writable and executable memory is forbidden and PHP's `Allocation of JIT memory failed` warning would
  become an exception, once per thread (not reproduced).
- PCRE's limits bound the work per start position, not in total: `/(?:a|a){17}[bc]/` on 6,000 `a` ran 3.7 s with
  the JIT, 37.5 s in the interpreter and 47.5 s in `pcre2-oxide`, with no limit error. A total budget is a sandbox
  matter whichever engine runs.

**Recommendation.** If the regex engine is to be Rust, vendor a PCRE2 port behind the existing module, with its
tables regenerated for Unicode 15.0, and keep the C library as an unpublished differential oracle (it is what found
the crash below). Not another dialect behind a translator: the port's losses are 28 error messages and the JIT's
artefacts, the translator's are wrong answers. Not a registry dependency either: the three ports (`pcre2-oxide`,
`hc-pcre`, `erly-pcre2`) are days to weeks old, one published four versions in four days, and none can pin Unicode
15.0. Whether to do it at all depends on what it is for. It removes the workspace's only `unsafe`, 114,355 lines of
C and the one build blocker for wasm32; it does not remove the need for a C toolchain while `stacker` stays, and it
trades a library that is exact by construction for 39,000 lines of young, machine-translated code whose exactness
is measured. Do it when wasm32 or cross-compilation is wanted; until then forward a `jit` feature through `twig`.
Confidence: medium.

### 2.2 Stack growth

`stacker` does two things: it tells how much stack the thread has left, and it runs a closure on a fresh segment
when little is left. Every recursion whose depth a template, its data or the host decides goes through it (86
sites: 50 in compile-time walks, 2 in the VM, 32 over run-time structures, 2 around PCRE2's compile and JIT
compile). Only 37 of the 84 other sites can return a clean error.

What it buys is not parity. The six limits that reproduce PHP's own stack errors at measured depths
(`MAX_COMPARE_DEPTH` 34,661, `MAX_TO_STRING_DEPTH` 9,452 and so on) are tier C. The guarantee is that the parser's
10,000 levels and any `max_depth` work on any thread in any build profile, and that an untrusted template cannot
overflow the stack, which is a process abort. The guide (`src/guide/threads.md`), the CHANGELOG and three rows of
`reference/deviations.md` promise it.

| measured without growth | release | debug |
|---|---|---|
| nested `for` tags on a 1 MiB thread | 257 | 60 |
| macro recursion on a 1 MiB thread | 398 units | 136 units (the default `max_depth` is 200) |
| `==` of nested arrays on a 1 MiB thread | 2,044 levels | 425 levels |
| the 27 deep tests pass on a thread of | 64 MiB | 1 GiB (26 of them) |
| the rest of the suite on 2 MiB threads | | everything but 46 depth tests: 64 of 70 test binaries, 1,727 tests, all 509 fixture tests among them |

Real templates nest at most 18 tags and chain at most 26 `~`; parsed by twig-rs, the 13,980 corpus templates that
parse with stub callables need at most 32 of the parser's nesting levels. How deep data-driven recursion goes (73
self-recursive macros in 25 projects) was not measured. A recursive macro called through `map`, or an include
inside an embedded block, costs two to four units per level of the tree it renders: without growth, on the 768 KiB
a budget could assume, a debug build stops at 23 or 24 levels of such a tree and a release build at 68 to 78.

| design | reaches | result |
|---|---|---|
| segments as scoped threads with a chosen stack size | L1, L2 | does not compile: a `Send` bound fails at 27 of the 81 closure sites (`fmt::Formatter`, host `Serialize` types, public traits). Six thread-locals would have to be carried across, one of them the per-template sandbox switch. A switch costs 53 to 161 µs against 7.5 to 11.3 µs. No threads on wasm32 |
| a stack budget and no growth: the existing safe address probe against a limit armed at entry, an error where the site can return one, a counter or an unwinding failure where it cannot, iterative drops, and a helper that runs a render on a thread of known size | L1, L2; at L3 counters only | works, with lower limits, for about 300 added lines and two test configurations; with `stacker` kept as an option nothing is removed. std cannot read a thread's stack bounds, so on a thread the engine did not start the budget is an assumption; frames differ 2.4 to 5.6 times between debug and release. Without the counters a sandboxed template can abort the process: `Array::identical` returns `bool` and walks arrays a template builds |
| explicit stacks instead of recursion | | realistic for the 9 drop sites; not for the parser (extensions call back into it), the code generator or the VM |
| `corosensei` in place of `stacker` | L1 | switches stacks with `global_asm!`, with a build script that compiles nothing; still foreign functions for the segments, no wasm32 |

**Recommendation.** Keep `stacker`. While PCRE2 is C, removing it changes no build requirement; after that it still
costs a C toolchain and gives a guarantee the sandbox relies on. On wasm32, where switching stacks probably cannot
work (read from the sources, not run), only counters can bound recursion: they have to stay well above the 32 to 35
units real templates need, an unwinding failure aborts under `panic = "abort"`, and a helper thread loses the
per-template sandbox switch unless it is carried over. That is the path of that target only, with `stacker` an
optional dependency that native builds keep on.

What was done instead, on 2026-12-21: the `corosensei` row of the table, with one change that removes its open
point. Only a segment counts as stack with room, so nothing has to ask for the bounds of a thread's own stack, and no
`unsafe` is added. `research/stack.md` ("Segments without a C compiler") has the design, what ran on Windows, Linux
and aarch64, and the cost: about 30 ns per render. The targets it does not cover got the second row of the table on
2026-12-24: a stack budget with an error, and a count of levels on wasm only (`research/stack.md`, "Where the stack cannot
grow").

### 2.3 What else stands before wasm32

With the C step replaced by stand-in tools, all of `twig` (default features and `glibc-iconv`) type-checks for
`wasm32-unknown-unknown`: PCRE2's C is the only build blocker, and nothing breaks on a 32-bit `usize` at compile
time. At run time `SystemTime::now()` panics there and is called at three sites (the compile timestamp of every
template, the default date clock, the random seed). Since then (2026-12-24) wasm32-wasip1 ran in Node.js, which has a clock
(`research/stack.md`), and wasm32-unknown-unknown up to the first of these panics.

## 3. Parity that could go

Lines are hand-written lines removed, net of what a replacement adds; generated lines are given separately because
they cost reading, not maintenance. "Pinned by" names the project's own oracle vectors: no row below fails an
upstream fixture or a ported PHPUnit test unless it says so.

### 3.1 Code that nothing reaches

No template and no engine code calls these; removing them changes no rendered output. All of them are public items
of a crate, some of them advertised in a README, so each is a decision about whether `twig-value`, `twig-unicode`,
`twig-date` and `twig-pcre` are toolkits of PHP functions in their own right or the engine's support libraries.
`twig` re-exports `twig-value` as `twig::value`, so those rows change `twig`'s API whatever the answer.

| item | lines | note |
|---|---|---|
| the lexer's and the AST's own copies of numeric-string, loose comparison and float formatting code (`src/lexer/php.rs:98-433`, `php_var_export_float`) | 460 | the suite passes with the callers routed to `twig-value`. One of the five pairs differs on doubles that are an exact tie (887 of 30 million), where the AST copy prints the odd digit in tree dumps and is probably the wrong one |
| `twig-value` builtins without a caller: nine sort functions and every flag but `SORT_REGULAR`, `strnatcmp`, 13 array functions, `print_r`, `vsprintf`, seven rounding modes, shifts, the legacy `mt_rand` mode | 1,350 to 1,400 | 36,582 of the 41,808 float rows of `round.json` are the unused modes. Takes Zlib out of the licence expression. `ArrayObject`'s sort methods and `sort('strnatcmp')`, both deviations today, would need them again. `var_export` stays: it is the README's example |
| PHP string functions the engine never calls (`basic.rs`, `ctype.rs`, `levenshtein`, `str_replace`, three-argument `strtr`, `urlencode`) | 850 | `examples/symfony_shims.rs` uses two; the fixture harness uses three to port Twig's test extension |
| `html_entities.rs` and the `htmlspecialchars` options Twig never passes | 170, and 2,389 generated | the table is read only when `double_encode` is false |
| `twig-unicode` tables and functions without an engine caller (case folding, 35 of 37 properties, `mb_str_split`, `mb_ucfirst`, ...) | 270, and 3,200 generated | the engine uses four items of the crate |
| the procedural date functions of `twig-date` (`functions.rs`) and timelib helpers PHP itself never calls | 770 | PHP functions cannot be called by name from a template. Under 2 KB of binary: the linker drops them already |
| `twig-pcre` API the engine never calls | 430 | see 2.1; the JIT switch stays |
| `CoreExtension`'s static helpers, `TwigMacro`, a branch of the constant registry the engine never takes | 485 | used by the ported PHPUnit tests only, but described in the guide and reachable by hosts |
| parameter lists of built-in callables declared twice (`extension/core.rs` and 59 bind sites) | 240 | a generic binder; the lists agree at the 23 sites compared, the rest is unproven |

About 5,000 hand-written and 5,600 generated lines.

### 3.2 Artefacts of PHP's implementation

Behaviour a Rust host cannot set up, or that needs a template PHP rejects, a pathological input or a limit.

| item | lines | what changes | pinned by |
|---|---|---|---|
| `twig-iconv` and the `glibc-iconv` feature (deleted on 2026-12-23) | 4,409, and 4,912 generated; 9.97 MB tracked | with the feature only: 10 of glibc's 1,180 names and 4 direct pairs. Both converters give the same results and diagnostics in 30,749,312 conversions over the 245 converters they share, and the clean-room one passes all 33,227 of `twig-iconv`'s own checks it supports. The LGPL question leaves the tree and `twig` can be published; the history keeps it (commits 6a1f100 to 2a37693 are on `origin/master`) | its own 8.9 MB of vectors |
| the sljit JIT, and the lexer's three constants that imitate its stack limit | 53,747 of C; 40 | section 2.1; a string literal with more than 8,190 escapes lexes | 39 of 1,678 cases; 11 of 453 lexer cases |
| PHP's ParseError and compile errors for the code Twig would generate | 355 | `{{ x\|default(...[]) }}`, `[...true]`, `attribute(x, ...y)`: templates PHP cannot load. Replace by an own SyntaxError; plain deletion lets some of them render | 54 of 84 `compile_errors` cases of `tests/engine.rs`, which cannot be marked, only edited; 2 fuzz vectors |
| the separate cast of a constant array operand of `~` | 20 | the order of two diagnostics | 22 vectors |
| the cache of macro defaults PHP cannot fold | 60 | the number of warnings of a default such as `-'1a'` | 4 of 27 vectors. Removing the evaluation too changes 15 and the TypeError text |
| PHP's constant-folding model, once the rows above and the first two of 3.3 are gone | 550 | nothing by itself. Macro defaults (`a = -1`, `a = [1, 2]`) need a small evaluator in its place | |
| resolution of class and static callables | 300 | the text of the error for forms that never run in twig-rs. Two deprecated forms that do run would stop: `[object, 'Class::method']` for a registered class and `[object, 'self::method']`. (PHP runs `sort('strcmp')`, an existing deviation this neither fixes nor worsens) | about 80 of 96 vectors |
| the generated table of Twig's 287 classes | 2,649 generated; about 120 builder lines removed, 110 written | a hand table of the 18 classes that have or inherit constants and the 2 enums. `1 is constant('Twig\\Markup::FOO')` reports an unknown class | 306 of 534 vectors |
| class scopes and visibility in `constant()` | 110 | `constant('self::...')`; four private constants become readable | part of the same vectors |
| `Twig\Source` objects with a lazily resolved path; `Markup::__construct()` from a template | 470 | `getSourceContext().getColumn(3)`, `m.__construct('y', [1])`. `Source::with_lazy_path` is public API. `__construct` must stay a name the sandbox policy refuses | 111 fuzz vectors; ported tests in `tests/upstream/runtime/environment_test.rs` and `source_test.rs` |
| the SPL object surface behind `filter` and `slice` | 200 | `(it\|filter(f)).getInnerIterator()`. The result must stay a `Traversable` that the sandbox checker searches, with duplicate keys and repeated iteration (`filters/filter.test`) | |
| PHP's dimension writes when `loop` is not the loop's own array | 180 | `{% set loop = 'x' %}` in a loop body. The replacement must leave a foreign value alone: `{% for loop in users %}` renders in PHP | 21 vectors |
| `FilesystemLoader`: the port of PHP's URL parsing, `file://` roots, PHP's warning texts, the error cache | 260 | a short scheme rule disagrees with PHP on 2,071 of 58,150 recorded `is_absolute_path` cases (`C:`, `a:`). The error cache is also unbounded | those cases |
| date classes: serialisation magic methods, the last-errors state | 235 | `d.__serialize()`, `date().lastErrors` | 13 fuzz vectors |
| packed and hash layouts of arrays; the standard property write handlers; `ArrayObject` flag behaviour and `RecursiveArrayIterator` children | 400 to 450 | host code, `twig-date` and the fuzz factory call the handlers. `seek`, `SeekableIterator`, `getFlags`, `getIteratorClass` and the method names stay: `slice` and the fixture harness use them | parts of `array_ops.json` and `objects.json` |
| PHP's stack and memory limits at the oracle's depths | 150 to 200 | only with section 2.2 | `tests/stack.rs`, `tests/stack_runtime.rs` |

About 7,800 hand-written and 7,600 generated lines; more than half of the hand-written ones are `twig-iconv`.

### 3.3 Diagnostic detail

| item | lines | what changes | pinned by |
|---|---|---|---|
| PHP's line for an error inside a literal that spans lines | 370 | `{% include 'x' with {a: 1,\nb: n / zero} %}` reports line 2 where PHP reports line 1. The rule that remains (the last marker Twig wrote; a call keeps the line where it starts) is the one `reference/deviations.md` already accepts for node classes of extensions. PHP's own answer changes with `strict_variables` | 116 of 5,351 parity and fuzz vectors, the line only |
| the swap of commutative operands | 155 | `{{ 7 * arr }}`: `Unsupported operand types: int * array` where PHP says `array * int`, the text of an error for a realistic mistake; the order of two warnings | 73 vectors, and 7 cases of a test of the project's own that cannot be marked |
| PHP's sending order of spread arguments | 120 to 145, and the callee branches in `src/vm/interp.rs` and `src/runtime/attribute.rs` | which of two errors a wrong call reports; the odd valid form `f(...{b: 1}, ...[2])` becomes an error | 23 vector files mention the text |
| the checker's walk of arrays outside the sandbox | 20 | a NaN warning; 2.6 to 11 ns per element of every wrapped array for hosts with the deprecated non-global `SandboxExtension`. The early return must test `is_sandboxed()` first | 36 fuzz vectors, `tests/sandbox_walk.rs` |

About 700 lines. Coarser line rules were tried and are worse: the last marker for calls too fails 165 vectors and 51
cases of `tests/engine.rs` and the error-line sweep, the line of the node 231 and 65, and both move the line of an
ordinary multi-line call.

### 3.4 Features with little measured use

These are product decisions, not clean-ups: a template that uses one changes output or stops rendering.

- **Legacy charsets.** The clean-room converter beyond the Unicode charsets, ASCII and ISO-8859-1: 218 single-byte
  codepages (206 lines and 17,637 generated), 13 CJK multi-byte charsets (830 and 6,469), ISO-2022 (662), their
  share of the common files (862 and 255), 20.5 MB of vectors. In the corpus no template, no `escape` call and no
  project configuration uses a charset other than UTF-8 outside tests, and `convert_encoding` occurs 4 times in two
  profiler panels; one of them, Symfony's mailer panel, converts from whatever charset a mail declares. Symfony,
  Craft and LimeSurvey pass a charset that deployers can change. Against cutting: `convert_encoding` and `escape`'s
  charset argument need no host option; `filters/convert_encoding.test` uses ISO-2022-JP and would fail; a host
  with a single-byte charset works today except for the four case filters; the saving is tables. Removal would
  also be invisible to the fuzz regression suite, whose `unsupported-by-twig-rs` rule accepts the new errors for
  about 85 vectors. `encoding_rs` is no equivalent (172 of 1,180 names; `ISO-8859-1` means windows-1252; no
  UTF-32). A separate crate behind the existing `IconvBackend` trait would keep the work and halve `twig-value`.
- **`DatePeriod`** (1,069 lines). Only a Rust host can construct one, but `constant('DatePeriod::EXCLUDE_START_DATE')`
  works without one, a template can build a second period from one it was given, and iterating a period is real
  PHP usage (calendars). 36 recorded cases and 8 fuzz vectors, 6 of them with output.
- **PCRE-only constructs** in `matches`, if the engine becomes another dialect (section 2.1).
- **`createFromFormat`** (980 lines) and the timezone listing methods (305): callable from a template through an
  instance, no known use. Too small to be worth deviation rows.
- **PHP's 549 global constants.** `constant()` has 1,115 uses in 31 projects, 103 of PHP globals (80 `JSON_*`).
  Pruning the generated table saves no logic and every cut is a guess.
- **The sandbox source policy**, deprecated in Twig 3.27: a feature cut that fails at compile time for hosts using
  it, with 36 call sites and the fuzz generator to change.

### 3.5 What has to stay

| item | why |
|---|---|
| the port of glibc's `pow` (980 lines with the software `fma`) | `f64::powf` on Windows differs in about 0.09% of results at full precision (`json_encode`, `dump`, `==`) and in a few per million of `{{ x }}`; the `libm` crate in 3,049 of 46,521 recorded rows, and it prints `10 ** -5` as `9.999999999999999E-6` |
| `zend_sort` | on mixed numeric and alphanumeric strings a stable merge sort differs in 2,041 of 3,600 sampled arrays (`['5', '3b', '10']`); `slice::sort_by` panics on PHP's comparison in 506 |
| PHP's `round()` | `1.005\|round(2)` is 1.01 in PHP and 1 with scale, round, unscale; 931 of 400,000 values with three decimals differ |
| float formatting and parsing | already std's, with PHP's layout and two observable quirks of `zend_dtoa()` on top |
| the strtotime scanner and timelib's arithmetic | a subset parser changes ordinary strings (`'10.11.24'`, `'2024-02-30'`, `'noon tomorrow'`); jiff resolves 210 of 823 recorded DST folds as PHP does and breaks down 80 of 2,336 recorded `diff()` results differently |
| the embedded timezone database | `jiff-tzdb` of the same IANA release gives the same offsets from 1970 to 2100 and differs before 1970 in 95 of 598 zones and in the DST flag of 7 (another form of the data). The realistic risk is a bundled release that lags: `chrono-tz` 0.10.4 carries 2025b and is wrong for America/Vancouver today |
| the case mapping tables of `twig-unicode` | std gives the same results at Unicode 17.0, but its tables follow the compiler: 56 code points differ on Rust 1.88 and 41 on 1.100. Title case has no stable std function |
| Twig's marker model for lines, `-x ** 2`, the shared node of `a?.b ?? c` | lines of ordinary multi-line calls; values; a second evaluation of a method call |
| the diagnostics channel | about 470 signatures to rewrite to save about 400 lines, and the `Error` policy the fixture harness runs under |
| the sandbox | at least 16 of 55 projects use it in production code, 10 implement their own policy; no template uses `{% sandbox %}` |
| dates | Twig's `date` filter has 371 uses in 42 projects; `.format(` is called on date objects in 12, and 17 of 42 `date()` calls are compared with `<` or `>` |

### 3.6 What a removal costs outside the code

- The oracle is PHP, so a vector that stops matching cannot be recorded again. Parity and fuzz vectors can be marked
  `known_mismatch`; the topics of `tests/engine.rs` cannot, and have to be edited by hand.
- Differential fuzzing compares lines, messages and diagnostics exactly. Every dropped emulation needs a rule in
  `crates/twig-fuzz/src/kit/diff.rs` or a restriction of a generator, or its mismatches come back as noise.
- Each row needs its line in `reference/deviations.md`; rows that are API (3.1) need the guide, the READMEs and the
  CHANGELOG.
- Trimming a vector file means editing its `*.gen.php` generator and running the Docker oracle, or the two drift
  apart.

## 4. Build time, binary size, repository weight

- **The slow unit of a debug build is the date scanner, and the cause is overflow checks.** (Fixed on 2026-12-23: a debug
  build of `twig-timelib` went from 66 s to 6 s.) A clean debug build of
  `twig` took 89.9 s, of which `twig-timelib` 71.7 s (81 s in the review's run): its one generated `scan()`
  function has 5,895 overflow-checked operations on the cursor. With the generated file patched to the wrapping
  operations that two re2c settings would emit (`YYSKIP` and `YYLESSTHAN` in
  `crates/twig-timelib/tools/scanner_rules.re.rs:5,8` and `iso_scanner_rules.re.rs:5,8`; the scanners were not
  regenerated), the unit takes 9 to 15 s, its tests pass, and a clean debug build takes 49.8 s. A host that
  optimises dependencies in its dev profile pays 452 s for the unit today, 333 s of it in LLVM, and 74.5 s after. A
  profile override in this workspace would not reach hosts. `research/timelib-port/README.md` said dependants were
  unaffected, which is wrong in debug.
- **Release builds do not gain from that.** (Fixed on 2026-12-24: the scanner's state machine is tables now, and an
  optimised build of `twig-timelib` went from 40 s to 3 s.) LLVM spends about a minute on `scan()` at every
  optimisation level tried, and PCRE2's build script followed by `twig` is on the critical path.
- **PCRE2's C** costs 15 to 45 s of CPU and, with the scanner fixed, about 19 s of a debug build's wall time, of
  which `cc`'s `parallel` feature returns 12 (37.8 s for a clean debug build). `pcre2_match.c`, the interpreter, is
  half of it; the JIT unit about 5 s in release and 12 s in debug.
- **A release `hello` is 7,515,136 bytes.** Of the 7.37 MB the linker map attributes: `twig` 37.4%, `twig-value`
  16.5% (charset tables 360 KB), the `regex` family 20.4%, `twig-timelib` 10.9% (the zone data 357 KB, the scanner
  215 KB), PCRE2's C 6.7% (the JIT about 210 KB). The lexer builds every pattern with `unicode(false)`: `regex`
  without its Unicode features saves 472,064 bytes and passes the lexer, fixture, engine and parser tests.
  Hand-written matchers for the lexer's 14 patterns would drop the four `regex` crates altogether (1.05 MB after
  that change); not tried.
- **The repository tracks 173.4 MB, 143.75 MB of it 236 vector files.** None of it ships: the six crates to be
  published (all but `twig-iconv`) are 401 files and 13.68 MB.
- **Tests:** 2,248 pass in about 7 minutes on a loaded machine. The two charset tests are about half of the summed
  test time of a debug build; they take 195 s in debug and 52 s in release. The 35 integration test binaries of
  `twig` are 470 s of the 1,226 s of compile units and 597 MB of executables; grouping them loses nothing.
  `default-members` without `twig-fuzz` takes 97.5 s of units out of a plain `cargo test`.

## 5. Found on the way

1. **A crash, fixed in ba6e5e5.** `matches` with a `u` pattern in which a multi-byte literal is optional
   (`'/^é?$/u'`, `'/é*/u'`), tried on an empty subject, ended the process with an access violation.
   `crates/twig-pcre/src/pcre2.rs` passed `b"".as_ptr()` for an empty subject, which is address 1, and PCRE2
   computes `end_subject - length`. Because a constant pattern is checked against `''` at parse time, loading a
   template that contained such a pattern was enough, inside `{% if false %}` too. The differential fuzzing of the
   Rust port against the C library found it.
2. **Three stores that grow without bound** in a long-running host: `FilesystemLoader`'s error cache (20 MB after
   100,000 distinct missing names, which a template with data-dependent includes can drive), compiled string
   templates (62 MB after 20,000 distinct `render_string` sources; `template_from_string` reaches it from a
   template), and the notice list under the `Collect` and `Error` policies.
3. `{{ 12 matches '/(*NOTEMPTY)x*/u' }}` prints 1 in PHP and 0 in twig-rs (PHP flags the string of an int or float
   as valid UTF-8 and its JIT path then ignores the verb); `reference/deviations.md` described a model the engine
   does not use, and now describes this.
4. `cargo test` of the packaged `twig` crate does not compile: `src/extension/runtime/strings/mb.rs:826` includes a
   vector file the package leaves out.
5. `constant()` strips a leading backslash twice: a name with two of them (`\\DATE_ATOM`) is found where PHP finds
   none.
6. The published `twig-value` would ship two C probes, five PHP generators, two PHP includes and a shell script
   from `src/`.

Items 2, 4, 5 and 6 are listed under "Remaining work" in `plans/engine.md`. Stale text found on the way (the root
manifest's comment on the clean-room converter, the web framework examples still listed as open, the count of
ignored tests in the roadmap, comments naming a `pow.json` that became `math.json`, the build cost in
`research/timelib-port/README.md`) was corrected in the commit after the one that added this note.

## 6. Open

Answered by the owner on 2026-12-23: the sub-crates are internal, fuzzing ends, a template developed here need not run on
PHP, and targets without stack switching get counters (`plans/roadmap.md`, phase 6).

The owner decided on 2026-12-21, against the recommendations of 2.1 and 2.2: no C compiler in the default build,
`matches` on the `regex` crate's syntax, UTF-8 as the only charset, PCRE2 and the legacy charsets kept behind a
`true-twig` feature, and `stacker` replaced by a way to grow the stack that needs no C compiler (done, section 2.2).
The plan is in `plans/roadmap.md`, phase 6. The questions as they stood:

Decisions the numbers do not make:

- Are `twig-value`, `twig-unicode`, `twig-date` and `twig-pcre` toolkits with an API of their own, or the engine's
  support libraries? All of 3.1 follows from the answer.
- Is the offset in a PCRE2 compile error part of what must stay exact? It decides between the vendored port as it is
  and back-porting the offsets (24 of the 28 differences are a shift by one).
- Is wasm32 (the playground) or cross-compilation without a C toolchain a goal? If neither is, the C and
  `stacker` cost a compiler that hosts usually have.
- Does differential fuzzing continue? If it does, each dropped emulation costs a rule (3.6).
- Should a template developed on twig-rs also run on PHP? It decides whether simplifications in the permissive
  direction (a spread PHP rejects that renders here) are acceptable.
- Are hosts with a legacy charset in scope for the first release?

Not determined: Linux, macOS and machines with few cores (every number is from one Windows machine); how deep
real applications recurse at run time; what private applications put into `matches` and pass to `|date` (about 350
of the 445 `|date` inputs in the corpus are variables, nearly all host data); behaviour on wasm32 at run time;
whether a table-driven scanner built from the same 50 rules equals the generated one (14 strings were compared).
