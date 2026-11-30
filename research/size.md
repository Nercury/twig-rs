# Cost and the size of templates

The sandbox renders untrusted templates, so a small template must not cost disproportionate CPU time or memory where
PHP Twig does not. After the stack growth (`research/stack.md`) let templates nest up to the parser's limit of 10,000
levels, adversarial hunts on the stack branch (d903115) found inputs within every documented limit that took minutes or
gigabytes in twig-rs and a fraction of that in PHP. This note records them, what PHP does with the same input, the
causes and the fixes, and the costs that remain because Twig has them too.

## Method

- twig-rs: release builds, a probe outside the workspace that compiles (`Environment::load()`) and renders each input
  on a thread of 1 MiB (the stack of the Windows main thread), with a counting global allocator for the peak of live
  heap memory; Windows x64, rustc 1.100.0, 2026-11-30. "Before" is d903115, "after" this work.
- PHP: the oracle (PHP 8.5.13, Twig 3.31.1, `research/php-oracle/`), one container per input, timed inside PHP
  (`microtime()` around `$twig->load()` and `render()`, without the start of the container), the peak from
  `memory_get_peak_usage(true)`, `memory_limit` 1G unless noted (4G for the largest, 128M where PHP's default decides).
- The machine was shared with other agents: times move by up to about 20% between runs; the differences below are
  factors of 10 to 10,000.

## The inputs, PHP, and twig-rs before and after

Times are compile (+ render where it matters); memory is the peak.

| input | PHP 8.5 / Twig 3.31.1 | twig-rs before | twig-rs after | cause, fix |
|---|---|---|---|---|
| 100,000 `{{ x }}` (700 KB) | 5.6 s, 1 GB (200,000: over 1G) | 10.2 s | 0.9 s, 249 MB | `ast::Nodes::push()` scanned every child for the next key: the key is kept |
| 30,000 / 100,000 sibling blocks | 0.94 s, 280 MB / 5.0 s, 919 MB | 7.5 s + 1.3 s render / 253 s (hunt) | 0.48 s + 0.03 s / 0.64 s + 0.06 s, 212 MB | name lookups of the parser's blocks, `Template::new()`, block tables and `merge()` scanned: names indexed (`Nodes`, `runtime::named_table::NamedTable`) |
| 30,000 / 100,000 sibling macros | 1.4 s, 411 MB / over 1G | 2.9 s / 217 s (hunt) | 0.43 s / 0.63 s, 227 MB | the parser's macro lookups, and the correctness visitor's root nodes (a `Vec` searched per macro): indexed, a set |
| `{% if %}` + 100,000 `{% elseif %}` | 3.8 s, 743 MB | over 90 s (25,000: 2.5 s) | 0.6 s | the same appends, and the code generator's lookups of the `IfNode` tests by key: lists are looked up at the key's position |
| 9,000 constant 62-byte strings joined by `~` (603 KB) | 0.08 s | over 90 s (229 s in the hunt) | 0.07 s + 0.06 s | the code generator folded both operands of every level again (O(n) folds of O(n) levels building O(n) strings): `PhpModel` keeps what each expression folds to (by address), folds a chain of `~` in one pass into one buffer, and does not fold the operands of `~` at all to find a constant array (a `.` never folds to one) |
| `'a' ~ 'a' ~ ...` / `x ~ x ~ ...` (9,000) | 0.09 s / 0.08 s | 19.5 s / 6.5 s | 0.07 s / 0.06 s | same |
| `(x ? 1 : 2) ~ ...` (8,000) | 0.41 s | 4.5 s | 0.11 s | same |
| `x and x and ...` (9,960) | 0.18 s | 12.4 s | 0.08 s | `compile_const()` of the left operand at every level: kept |
| `[[[...9,000...1]]]` / `[[[...x]]]` | 0.09 s / 0.89 s | 46 s / 67 s | 0.15 s / 0.08 s | `eval_const()` and `keeps_parsed_line()` of every level inside array literals: kept |
| `{% include 'e' with {a: {a: ...9,990}} %}` | `ParseError: memory exhausted` (PHP's parser) | 72 s | 0.22 s | same |
| `attribute(attribute(...4,000))` | `ParseError: memory exhausted` | 21 s | 0.08 s | the parser copied the arguments of `attribute()` (and `block()`) at each level: moved (`CallableArgumentsExtractor::extract_owned_arguments()`) |
| `max(max(...4,000))` | compiles in 128M (TypeError at render) | 19 s, 2.2 GB | 0.09 s, 4 MB | the code generator compiled copies of the arguments of every call the extractor returned, kept to the end and compared with the originals: it compiles the argument nodes themselves (`bind_arguments()`); the same for `random()` (3,000: 8.2 s, 1.3 GB before, 0.05 s after; PHP renders 1,000 in 12 MB), `join` (4,000: 34 s, 4 GB before), slices (4,000: 48 s, 5.7 GB), spreads and nested arrow functions (2,000: 37 s, 3.1 GB) |
| a macro of 100,000 prints, then 300 nested `{% guard function nope %}` | 9.3 s, 1 GB (as without the guards) | over 6 GB (7.8 GB, 19 s in the hunt) | 0.5 s, 249 MB | each discarded part copied every block, macro and embedded template parsed so far: the state is cut back to a checkpoint, with an undo log for replaced macros and imports |
| a macro of 20,000 prints, then 1,000 nested guards | 0.94 s, 188 MB | 7.8 s, 4.5 GB | 0.12 s, 46 MB | same |
| 1,000 nested guards with a macro in each | 0.07 s, 66 MB | 1.3 s, 739 MB | 0.02 s, 6 MB | same |
| 9,000 nested guards | PHP copies its documentation targets per level (3,000: 142 MB) | 0.54 s, 1.25 GB | 0.06 s, 14 MB | same |
| two arrays nested 34,000 deep, 10 x `==` | about 3 ms per comparison | 1.8 s | 0.34 s | the recursion guards of a comparison were a `Vec` searched at every level: a set past 16 levels |
| `dump()` of arrays nested 20,000 deep | 128M: fails from 5,000 levels (75 MB of output; 4,000 renders 48 MB) | 1.2 GB string, 2.6 GB | `Allowed memory size of 134217728 bytes exhausted` at 128 MiB of output (about 6,700 levels) | the output grows with the square of the depth: stopped at PHP's default memory limit, as for `sprintf` and the others (`reference/deviations.md`, "Memory exhaustion") |
| `[1, [1, ...20,000]]\|url_encode` | 128M: fails from 4,000 levels (3,000: 31.5 MB of output) | 1.4 GB string, 3.4 GB | the same error at 128 MiB (about 6,300 levels) | same |
| 4,000 / 16,000 `{% embed %}` | load 5.0 s / 166 s, render 0.04 s / 0.18 s | render 0.76 s, 2.6 GB / over 6 GB (30 s, 42 GB unbounded) | render 0.02 s, 27 MB / 0.09 s, 108 MB | each embedded template was looked up by a search of the file's tree and by its class key, which holds the whole template code for an `ArrayLoader` (copied and hashed at every embed): embedded programs are indexed by embed index, instances by an id of their class key |
| `dump(dump(...))` (debug), 1,000 / 4,000 / 9,990 levels | 1,000: 0.05 s, 16 MB; 2,000 and more: `ParseError: memory exhausted` | 0.82 s, 141 MB / 22.8 s, 2.2 GB / - | 0.02 s, 2 MB / 0.06 s, 6 MB / 0.15 s, 15 MB | the array the extractor makes of the arguments of a variadic callable (`dump`, host callables declared variadic) was made of copies of the argument nodes, aliased to them, kept to the end, and compiled: each level copied the calls nested in it. The array is compiled from the argument nodes themselves (`VariadicArguments::into_parts()`) |
| `{% set s = range(1, 2500)\|join %}{{ (s ~ s ~ ...)\|length }}`, 4,000 / 9,000 operands (8.9 KB each) | render 0.27 s / 0.33 s | 14.6 s / about 75 s | 0.02 s / 0.04 s | each level of a chain of `~` evaluated at runtime made a new string of its two operands, copying the string made so far, where PHP's `ZEND_CONCAT` extends the temporary string of its left operand in place (`zend_string_extend()`); twig-rs's strings (`Arc<[u8]>`) cannot grow. A chain of 16 levels or more compiles to its first concatenation, a `StringCast` of the right operand of each level above it (where its concatenation would convert it, so conversions, diagnostics and errors come in the same order) and one `ConcatStrings` at the top that joins them (`tests/vectors/engine/parity/concat_chains.json`). 9,000 literals of 62 bytes: render 0.06 s before, 0.002 s after |
| `{% use %}` of a trait of 20,000 blocks | | 1.9 s | 0.18 s | the trait's block table was a `Vec` searched per block and alias: indexed, with holes for unset blocks; the traits' blocks and aliases of a template are found by name |

## Speed

`cargo bench` (release builds), d903115 against fb3ac75 (all of this work but the last change below), each binary in a
process of its own, not pinned, alternating which runs first: 10 rounds of `compile/*` and 6 of `render/*` and
`micro/*` (1 s of warm-up, 3 s of measurement each); the ratio of criterion's medians in the same round, median over
the rounds. The machine was shared with other agents' builds: single rounds ranged from 0.33 to 1.75 for compile and
0.57 to 1.27 for render, so only the medians mean anything, and no change below about 5% shows.

| benchmark | fb3ac75 / d903115 | benchmark | fb3ac75 / d903115 |
|---|---:|---|---:|
| compile/dates | 0.849 | render/dates | 0.974 |
| compile/escaping | 0.925 | render/escaping | 0.984 |
| compile/filters | 0.899 | render/filters | 0.982 |
| compile/inheritance | 0.949 | render/inheritance | 1.038 |
| compile/loops | 0.982 | render/loops | 0.941 |
| compile/macros | 0.950 | render/macros | 0.996 |

The `micro` group was within 0.96 and 1.05, except `micro/text` (1.089). Renders that take a microsecond pay for the
second lookup of a load (the class key's id, then the instance by id): 12 rounds of `micro/hello`, `micro/print_int`
and `micro/text` with a second copy of the base binary gave 1.016, 0.997 and 1.009 for the copy and 1.070, 1.025 and
1.033 for fb3ac75; with the maps by class id hashed with foldhash instead of SipHash, 12 more rounds gave 0.991, 1.002
and 1.003 (the code before that change 0.987, 1.053 and 1.040), and `render/inheritance` and `render/macros` 0.972 and
0.992.

## Costs that remain

They mirror Twig: PHP has the same growth. None is bounded by the size of the template, so a host compiling untrusted
templates needs a memory bound of its own (for example a process with a memory limit) besides a size limit.

- **Exponential trees.** Twig copies nodes at each level of some expressions: `DefaultFilter` (the node for the
  `defined` test, its arguments shared between the filter and the `else` branch), `NullCoalesceBinary` (`clone
  $left`), `ElvisBinary` (`TrueTest::wrap(clone $left)`), and `GetAttrExpression` compiles its node twice for an array
  access in the sandbox. PHP's generated code grows exponentially, and so does its compile time; PHP stops at
  `memory_limit`. twig-rs copies the subtrees PHP shares, so the trees it builds grow by about 3 per level where
  PHP's code grows by 2 for `default`, but it compiles faster:

  | input | PHP: generated code, compile time, peak | twig-rs: compile time, peak |
  |---|---|---|
  | `x\|default(x\|default(...))`, 10 levels / 12 levels | 114 KB, 2.0 s, 88 MB / 452 KB, 49 s, 736 MB | 0.2 s, 42 MB / 2.1 s, 373 MB (before: 90 MB / 3.4 s, 803 MB, with the copies of the arguments of calls) |
  | `(((x ?? 1).y ?? 1).y ...)`, 10 levels | 14.8 MB, 5.3 s, 580 MB | 2.7 s, 348 MB |
  | `((x ?: 1) ?: 1) ...`, 16 levels | 6.1 MB, 1.7 s, 209 MB | 0.3 s, 78 MB |
  | `x[0][0]...` in the sandbox, 16 / 18 levels | 18.8 MB, 13 s, 394 MB / over 600 s | 0.09 s, 102 MB / 0.39 s, 407 MB |

  A cheaper representation would share the subtrees (twig-rs's syntax trees are owned trees) or compile the
  sandbox's second node once as a subroutine; neither is done.
- **Many embedded templates.** `EmbedTokenParser` injects four tokens into the stream for each `{% embed %}`
  (`TokenStream::injectTokens()`, an `array_splice()` in PHP, `Vec::splice()` here), which moves the rest of the
  stream: quadratic in both (16,000 embeds: twig-rs 4 s, PHP 166 s).
- **Null-safe lookups of attribute chains.** `GetAttrExpression::compile()` walks down its object chain for a
  null-safe node at each level (10,000 levels of `attribute()`: 0.3 s; PHP's own parser refuses chains longer than
  1,661).
- **`parent()` in a block of a trait.** `Template::yieldBlock()` merges the trait template's block table with the
  caller's (`array_merge()`) at each call: quadratic in both, with a larger constant in twig-rs (5,000 blocks calling
  `parent()`: PHP 0.23 s, twig-rs 2.1 s, over 90 s before), which builds the table of a template on each call instead
  of keeping it (a template's table holds handles of the template itself).
- **Chains of `~` nested to the right.** `a ~ (b ~ (c ~ ...))` copies the string made so far at each level in both:
  PHP's `ZEND_CONCAT` extends only its left operand in place. A left-leaning chain of fewer than 16 levels
  concatenates level by level in twig-rs (at most 15 copies of its result, where PHP extends one string).

`tests/scaling.rs` compiles and renders the inputs of the table at sizes where a quadratic cost would take minutes,
each within a deadline of 30 s (the slowest takes about 2 s in a debug build).
