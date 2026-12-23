# Differential fuzzing

What differential fuzzing against the PHP oracle found: generated templates, rendered by twig-rs and by Twig on PHP, in the
six rounds of roadmap phase 5 and the confirmation round of the second performance pass (round 7).

**Ended on 2026-12-23** (owner's decision): the rounds had run dry, with one raw mismatch in 360,000 cases, and the default
build now differs from PHP on purpose. The fuzzer (`crates/twig-fuzz`: 12 generators, the driver, the oracle client and the
minimiser, 35,000 lines) is in the history up to commit 25d86f0, whose version of this note also says how to run a round.
What stays: its regression vectors (`tests/vectors/fuzz`), the replay and diff (`tests/replay`), and the recorder for new
vectors (`research/php-oracle/tools/record-vectors.py`).

## Triage

- Check each cluster's minimised reproduction with the oracle in a fresh PHP process (`"isolation": "process"`).
  Batches without it share one process, where the order `asort()` gives distinct enum cases (by heap address)
  depends on the cases before, and a template compiled by an earlier case is reused without its compile-time
  deprecations.
- Classify it: a parity bug (P), an accepted deviation the diff cannot accept or a candidate for
  `reference/deviations.md` (D), or a harness artefact (T).
- Record a parity bug as `tests/vectors/fuzz/<family>/round<N>-<topic>.json`: the minimised vector and
  oracle-recorded variants, marked `known_mismatch` with the diagnosis as `reason`, and controls that match.
- Drive a batch full of variants of one cause with `--no-minimize` first, then minimise one case per cause.
- Probe variants of a cause with `twig-fuzz oracle <batch> --out <o.json>` and `twig-fuzz diff <batch> --oracle
  <o.json>`, and keep the ones a fix must get right as vectors.
- Long output diffs share the coarse signature `output:changed`, so the minimiser can drift to an unrelated
  difference (round 5: `c11007-00260m` ended at a `dump()` of a `TemplateWrapper`). `data_php` minimisation only
  drops top-level keys.
- Phase 5 kept its findings in a working list, `plans/parity-fixes.md`, removed when the phase ended (`git log --
  plans/parity-fixes.md` has every version). It held one entry per root cause: what it covers, a minimal
  reproduction, the upstream behaviour with citations, where twig-rs went wrong and how to check the fix, with an
  owner group that leads: G1 codegen and VM (`src/lltl`, `src/vm`), G2 runtime (`src/runtime`, `src/escaper`), G3
  callables (`src/extension`), G4 syntax (`src/lexer`, `src/parser`, `src/token_parser`, `src/visitor`, `src/ast`),
  G5 library crates, G6 fuzz tooling (`crates/twig-fuzz`, `research/php-oracle`). Commit messages, test headers and
  vector descriptions cite its item numbers; round 7 continued them with P44, T21 and T22, and the sample after its
  fixes with T23 (below), so the next item numbers are P45, D6 and T24.
- A fix ports the upstream code path and cites it (`reference/conventions.md`). It is done when its vectors replay
  identically; `twig-fuzz replay --update <files> --id ID...` then removes the markers of exactly those vectors.

## Rounds

| round | tree | cases | raw mismatches | found |
|---|---|---|---|---|
| 1 | the engine at the end of phase 4 | 8 families, the round-0 tooling run, the PHPUnit ports | about 1% of cases | P1-P30, D1-D5, T1-T9 |
| 2 | after the round-1 fixes | 80,000 (8 × 10,000) | 4 in 3 clusters | P31, P32, D2 without `debug` |
| 3 | after the round-2 fixes, with the families whitespace, unicode, dynamic and structure | 240,000 (12 × 20,000) | 17 in 10 clusters | P35-P37 (6 raw), D2 (7), the compile-time warning a cache silences (1), noise (T10, T11) |
| 4 | after the round-3 fixes | 360,000 | 5 | P40, T15 |
| 5 | after the performance pass (`fdc54d8`) | 360,000 | 4 | P43, T18, T19 (2) |
| 6 | P43 and T18 fixed (`4ad572c` and the fix) | 360,000 | 1 | T19 again: nothing new |
| 7 | the second performance pass (`dc83b8b`) merged with the harness fixes after round 6 (`080d932`): `1cd373e` | 360,000 | 3 in 3 clusters | P44 (1, older than the pass), T21 (1), T22 (1): nothing from the performance pass |

Items the table does not name came from the fixers' reports and from the rounds' cases that were not comparable.
Every P item up to P44 is fixed (P44 after round 7, below); D1-D4 are rows of `reference/deviations.md` (D5 was not
needed); of the T items, the gaps below are left.

Round 7, the confirmation round of the second performance pass and the baseline for the next round, with the
escaping and formats families as driven again after T21 and T22 (round 6, the exit round of phase 5: 348,747
identical, 11,246 deviations, 1 mismatch of T19, 6 not comparable):

| family | cases | identical | deviations | round 6 | mismatches | not comparable |
|---|---|---|---|---|---|---|
| expressions | 30000 | 29815 | 184 | 171 | 1 (P44) | 0 |
| callables | 30000 | 28966 | 1027 | 1062 | 0 | 7 |
| control | 30000 | 29866 | 134 | 141 | 0 | 0 |
| composition | 30000 | 29021 | 979 | 1064 | 0 | 0 |
| escaping | 30000 | 29454 | 546 | 566 | 0 | 0 |
| errors | 30000 | 29462 | 538 | 546 | 0 | 0 |
| formats | 30000 | 29729 | 271 | 281 | 0 | 0 |
| sandbox | 30000 | 28686 | 1314 | 1342 | 0 | 0 |
| whitespace | 30000 | 30000 | 0 | 0 | 0 | 0 |
| unicode | 30000 | 28114 | 1886 | 1879 | 0 | 0 |
| dynamic | 30000 | 27817 | 2183 | 2064 | 0 | 0 |
| structure | 30000 | 27858 | 2142 | 2130 | 0 | 0 |
| total | 360000 | 348788 | 11204 | 11246 | 1 | 7 |

- Deviations by rule (round 6 in brackets): `called in` suffixes 7,411 (7,432), `passed in` locations 668 (631), 535
  of them with a closure name (527), closure names 12 more (17), object handles 979 (1,004; expressions 144, callables
  477, control 87, formats 271), and the `not supported by twig-rs` errors of mbstring encodings 2,134 (2,162;
  unicode 1,886, escaping 218, callables 30). The rules `dump-string-length`, `silenced-compile-warning` and
  `memory-limit` never fired, no case was unsupported, and no case ran a second time.
- Beyond 5% of round 6: expressions (184 against 171), composition (979 against 1,064), dynamic (2,183 against
  2,064), control at 5% (134 against 141). Their generators did not change, and three of round 6's batches, driven
  with the round-7 tree, give round 6's counts again (composition 16001: 88 deviations; expressions 15001: 2 `called
  in` and 14 object handles; control 15001: 3 and 8): the seeds explain the differences (round 6's composition seeds
  gave 61 to 88 deviations a batch, round 7's 56 to 80). The sandbox family's generation changed (`NAN` elements,
  below) and stays within 5%.
- Not comparable: 7 callables cases of D3 (`Cannot use positional argument after argument unpacking`).
- Reach: every kind of sandbox security error (tag 4,097, filter 2,990, property 2,688, method 2,506, function 621,
  test 10); a `NAN` in the data of 2,896 sandbox cases, of which 290 raised the walk's `unexpected NAN value was
  coerced to bool` (624 warnings, 192 of the cases under a global sandbox), all identical (P43); `enum_cases()` in 534
  callables cases and 2,140 calls of `include()`/`include_only()` (T19); lexer options of the case's own in 4,413
  whitespace cases; a `DatePeriod` in 381 formats cases. Of what the performance pass changed: `@` timestamps in 556
  formats cases (its `@<int>` parse without the scanner) and `PHP_INT_MAX` in 3,149 expressions cases (the overflow
  of its fused int arithmetic).

## Harness fixes after round 6

Before round 7 the harness closed T19, T20, the gap P43 left in the generators and the false timeouts
(`git log -- crates/twig-fuzz`):

- T19. The callables generator sorts what may hold enum cases (a call of `enum_cases()`, an enum's `.cases`) with an
  arrow: `asort()` orders distinct cases by heap address (row "Enum ordering in `SORT_REGULAR`"), and also in a PHP
  process of its own the oracle gives other orders than twig-rs's stand-in (`[en, ue]|sort|join` and
  `en.cases|sort|json_encode` both differed when checked). A string template that prints `_self` gets no name or a
  name that is valid UTF-8, and `_self` (from `special()`) never reaches the arguments of `include()` or
  `include_only()`. The sandbox family's sort without an arrow (`coerce()`) takes one when the data holds an enum
  variable, which is what lets an expression hold two distinct cases. `min()`/`max()`, `<=>` in arrows, `in` and `==`
  compare enum cases alike on both sides (checked with the oracle in a shared process): `asort()` is the only order
  by address the generators reach.
- T20. Oracle containers are named `twig-fuzz-<pid>-<random>-<n>`, so a process that gets an earlier one's id does
  not meet the containers it left. A name that is taken all the same is given up once for the next one, after
  `docker rm` (not `-f`) of the container of that name. The client removes the containers it gives up (no progress,
  an error, a panic that unwinds, the client dropped) with `docker rm -f`, which also removes a container that was
  created but never started (`--rm` does not); a `docker run` that announces nothing for 5 minutes is an error
  instead of a hang. A client killed outright still cannot remove a container that was created and never started.
- P43. The sandbox family puts `NAN`, `INF` and `-INF` into its arrays (12% of the elements that are not objects;
  also the elements of its `Traversable` objects, a `stdClass` property, the leaf of `nest` and `iv`), so the walk of
  wrapped arrays and PHP 8.5's `unexpected NAN value was coerced to bool` are generated, sandboxed or not.
- Timeouts near the limit: the second run of a case that timed out where PHP finished it (see "Running a round").
  That the probe takes twig-rs 20 times longer with the SandboxExtension than without is the walk of the growing
  `_context`, which PHP does too and needed about 2 minutes for: neither a parity question nor a harness one.

How the changes affect generation: the expressions, control, composition, escaping, errors, formats, whitespace,
unicode, dynamic and structure families generate what they did. A callables case changes only where it reaches a
changed construct (5 of the 4,000 cases of seeds 15003 and 16002: a `{{ _self }}` template's name, a `sort` of
`enum_cases()`, and the draws after them). A sandbox case changes whenever its data has an element that is not an
object, which takes one more draw (1,550 of the 2,000 cases of seed 17008), so the sandbox family's counts move
against round 6's for that reason; about 9% of its cases hold a NAN, and about 1% raise the walk's warning (seed
25013: 186 and 16 of 2,000 cases, 26 warnings, 13 of the cases under a global sandbox).

The smoke round checked the fixes on their tree: one fresh seed of 500 cases per family (seeds 25001-25012 in the
order of the table) plus 2,000 sandbox cases (seed 25013), each through `generate`, `drive` (minimisation on,
`--timeout-ms 15000`, release build with `glibc-iconv`) and `diff` (twig-rs run again). No harness error, no second
run, no container left, and `twig-fuzz replay` of the 4,795 vectors passed:

| family | seed | cases | identical | deviations | mismatches | not comparable |
|---|---|---|---|---|---|---|
| expressions | 25001 | 500 | 496 | 4 | 0 | 0 |
| callables | 25002 | 500 | 475 | 25 | 0 | 0 |
| control | 25003 | 500 | 497 | 3 | 0 | 0 |
| composition | 25004 | 500 | 484 | 16 | 0 | 0 |
| escaping | 25005 | 500 | 493 | 7 | 0 | 0 |
| errors | 25006 | 500 | 491 | 9 | 0 | 0 |
| formats | 25007 | 500 | 496 | 4 | 0 | 0 |
| sandbox | 25008 | 500 | 478 | 22 | 0 | 0 |
| whitespace | 25009 | 500 | 500 | 0 | 0 | 0 |
| unicode | 25010 | 500 | 471 | 29 | 0 | 0 |
| dynamic | 25011 | 500 | 467 | 33 | 0 | 0 |
| structure | 25012 | 500 | 469 | 31 | 0 | 0 |
| sandbox | 25013 | 2000 | 1911 | 89 | 0 | 0 |
| total | | 8000 | 7728 | 272 | 0 | 0 |

- Deviations by rule: `called in` suffixes 201, `passed-in` locations 18 (12 of them with a closure name), object
  handles 20 (expressions, callables, formats), mbstring encodings `not supported by twig-rs` 33 (unicode 29,
  escaping 4).
- The sandbox seed 25008 had 58 cases with a NAN and 9 with the walk's warning (17 warnings); the callables seed
  25002 reached `enum_cases()` in 9 cases and `include()`/`include_only()` 32 times.

## Round 7

The confirmation round of the second performance pass ran on `1cd373e`: the pass (`dc83b8b`) merged with the harness
fixes above (`080d932`). Seeds 19001-22015, 360,000 cases, 3 raw mismatches in 3 clusters. Every minimised case also
ran against the tree before the pass (`a258816`, release build with `glibc-iconv`): none of them comes from the pass.

- **P44. The `odd` and `even` tests inside array literals reported an earlier line than PHP** (parity, G1; older than
  the pass, whose base reports the same lines; fixed after the round, `68dd222`). Minimised from
  `x19005-00668-logic`: `{{dump(([]??\ns)is\nodd)}}` makes PHP report `Unsupported operand types: array % int` at
  line 2; twig-rs reported line 1.
  - Twig compiles the tests inline (`OddTest`, `EvenTest`: `(node % 2 != 0)`, `(node % 2 == 0)`). PHP's `ZEND_MOD`
    carries `CG(zend_lineno)` as its last compiled operand left it: the literal `2`, which Twig writes right after the
    node, after the last debug marker inside it (the `// line 2` of the name `s`). `zend_compile_expr_inner()` sets
    `CG(zend_lineno)` to the line the scanner gave the literal.
  - twig-rs had the line right outside literals. Inside an array or hash literal (also the variadic arguments of
    `dump()`, which Twig passes as `...[...]`, and the arguments of a macro call) it reported the line of the literal
    or of the node's first token. The `%` operator written out, `divisible by`, `same as` and `is null` in the same
    places matched.
  - Cause: `Codegen::test()` (`src/lltl/codegen.rs`, `TestKind::Even | TestKind::Odd`) emitted the `2` without
    `Codegen::leaf()`, so the `Mod` took the `php_marker` the node's compilation left, which inside a literal need not
    be the marker in effect (after a constant PHP folds there, it is the literal's line). The fix makes the `2` a leaf,
    like the right operand of the `%` operator written out.
  - Vectors: `tests/vectors/fuzz/expressions/round7-odd-even-literal-lines.json`: the 12 that were marked until the fix
    (the minimised case, `dump()` arguments, list and hash literals, `even`, a name two lines down, a constant
    conditional, a name or a concatenation left of the name, a later element, `not`), 7 variants recorded with the fix
    (a macro call's arguments, `{% set %}`, `include ... with`, a `for` sequence, a concatenation over three lines, a
    test after one PHP folds, `even` in a hash two lines down: the tree before the fix reports line 1 for each) and 17
    controls.
- **T21. A template that comes back in a batch sharing one PHP process loses its compile-time deprecations**
  (harness). `esc-20003-1154`, `{{ v|spaceless }}`, came after `esc-20003-270` with the same template. Twig names
  the template class after the template's name and source, the extensions, `debug`, `strict_variables`, `use_yield`,
  the optimizations, the default escaping strategy and the sandbox policy, not after the cache directory, so PHP
  reused the class of the earlier case and did not raise the deprecation of `spaceless` again; twig-rs raised it.
  - The escaping family writes short templates that come back (`{{ v }}` 107 times within round 7's escaping
    batches), so its batches now run a PHP process per case (`escaping::batch_with()`). Its 15 batches were driven
    again: no mismatch, and of the 30,000 oracle results only `esc-20003-1154`'s changed (it has the deprecation now).
  - The other families whose batches share a process (expressions, callables with its id comment, control, errors,
    formats) repeated no template that raises a deprecation of its own when it is compiled.
- **T22. Milliseconds and microseconds of "now" in the formats family** (harness). `formats-21006-512` printed
  `{{ v1|first|date('yu\\PT-mw') }}` of a `DatePeriod` whose end is its start: the period is empty, so `first` and
  `last` are `null`, and `null|date` is "now", whose microseconds cannot match (PHP reads the clock at each call,
  twig-rs uses the time the oracle started rendering).
  - `first` and `last` of a period now get a format without `u` and `v`. The formats of dates of "now" also no longer
    name the `RFC3339_EXTENDED` constants (`v`, milliseconds), which become `RFC3339`: of 300 probe cases that printed
    "now" with `DATE_RFC3339_EXTENDED`, 5 differed.
  - 19 of the round's 30,000 formats cases changed; their 15 batches were driven again without a mismatch.
- The run: the 180 drives in 16 minutes, the 30 batches of T21 and T22 again in 7. Docker Desktop's engine faltered
  during the second run: one drive stopped with `502 Bad Gateway` and was run again, and five escaping drives needed
  three containers each, which the drive's log now reports as oracle incidents. No container was left, and `twig-fuzz
  replay` passed before and after the round (4,795 vectors, then 4,816).

## After round 7

P44 was fixed (`68dd222`, above), and a fresh sample checked the fix and the tree once more: release build with
`glibc-iconv`, `--timeout-ms 15000`, minimisation on, 6 drives at a time with `--jobs 4` (11 to 132 s a drive).

- The three batches of round 7 that had mismatches, driven again on `68dd222`: expressions 19005 gave 1,985
  identical, 15 deviations and no mismatch (round 7: 1,984, 15 and P44's case); escaping 20003 (1,958 and 42) and
  formats 21006 (1,987 and 13) gave their counts of round 7 after T21 and T22 again.
- A fresh sample of 5,000 cases per family, one seed each (23501-23512 in the order of the table), 60,000 cases on
  `68dd222`, 1 raw mismatch (T23, below):

| family | seed | cases | identical | deviations | mismatches | not comparable |
|---|---|---|---|---|---|---|
| expressions | 23501 | 5000 | 4975 | 25 | 0 | 0 |
| callables | 23502 | 5000 | 4830 | 170 | 0 | 0 |
| control | 23503 | 5000 | 4974 | 26 | 0 | 0 |
| composition | 23504 | 5000 | 4823 | 177 | 0 | 0 |
| escaping | 23505 | 5000 | 4912 | 88 | 0 | 0 |
| errors | 23506 | 5000 | 4919 | 81 | 0 | 0 |
| formats | 23507 | 5000 | 4952 | 47 | 1 (T23) | 0 |
| sandbox | 23508 | 5000 | 4770 | 230 | 0 | 0 |
| whitespace | 23509 | 5000 | 5000 | 0 | 0 | 0 |
| unicode | 23510 | 5000 | 4688 | 312 | 0 | 0 |
| dynamic | 23511 | 5000 | 4667 | 333 | 0 | 0 |
| structure | 23512 | 5000 | 4649 | 351 | 0 | 0 |
| total | | 60000 | 58159 | 1840 | 1 | 0 |

- Deviations by rule: `called in` suffixes 1,201, `passed in` locations 113 (84 of them with a closure name), closure
  names 3 more, object handles 167 (expressions 17, callables 83, control 20, formats 47), and the `not supported by
  twig-rs` errors of mbstring encodings 356 (unicode 312, escaping 43, callables 1). No case was unsupported, none
  ran a second time, no harness error, no container left.
- Per 1,000 cases every family's deviations stay within the noise of a 5,000-case sample around round 7's rate (the
  largest gap, dynamic: 66.6 against 72.8, 1.6 standard deviations of a Poisson count).
- **T23. The oracle's probe of the wall-clock mode missed intervals with a date part or a long time part** (harness,
  G6). `formats-23507-841`, `{{ date(v0, 'Europe/Dublin').sub(v2)|date(v1, false) }}` with `v2 = new
  \DateInterval('P9MT62825H6M7S')`, came out one hour later in twig-rs than in PHP (minimised to the same subtraction
  from `date(0, 'Europe/Dublin')`: PHP 06:53:53, twig-rs 07:53:53, GMT).
  - `new DateInterval()` gives an interval whose `add()`/`sub()` take the time part in wall-clock time
    (`timelib_sub_wall()`: the date part on the local time, then the time part on the timestamp), the other ways of
    making one give civil time (unless `__set_state()` is given `civil_or_wall`; a clone keeps the mode), and PHP
    shows the mode nowhere. `interval_is_wall()` (`research/php-oracle/lib.php`) probed it by adding and subtracting
    the interval around the end of DST in New York and comparing with a civil copy. Here the nine months moved that
    arithmetic away from the end of DST, and the hours, about seven years, ended in the offset they started in, so the
    typed tree had no `"wall": true`; twig-fuzz rebuilt the interval in civil mode, and twig-rs took the hours on the
    local time (`timelib_sub()`), as PHP does with a civil copy (PHP gives 07:53:53 for
    `unserialize(serialize($v2))`). The engine was right, and so was the tree before the performance pass
    (`a258816`), which gives the same output.
  - The probe now takes a clone of the interval, which keeps the mode (`date_object_clone_interval()`), with its date
    part dropped and one second as its time part, adds it to the last second of DST in New York, subtracts it from
    the first second after it, and compares with an unserialize()d copy of the clone. A createFromDateString()
    interval (`from_string`) is civil and is not probed: its unserialize()d copy would be parsed from `date_string`
    again. Of 24 kinds of intervals (`new`, cloned, unserialize()d, `__set_state()` with and without `civil_or_wall`,
    `diff()`, createFromDateString(), properties written afterwards), the old probe missed 6 of the 10 wall-clock ones
    with a time part; the new one marks those 10 and none of the 10 civil ones.
  - Re-check with an image built from the new `lib.php` under a tag of its own (`twig-oracle:3.31.1-t23`, so that the
    work running beside this one kept round 7's image): the 45 round-7 batches of the families whose data holds
    intervals (formats and sandbox 21001-21015, callables 19001-19015) and the sample's formats, callables and sandbox
    batches, 105,000 cases, gave the counts of their first drives again but for `formats-23507-841`, which matches
    now. Their typed trees hold 1,151 wall marks (the sample's three batches 149, against 25 with the old probe).
  - Vectors: `tests/vectors/fuzz/formats/t23-wall-intervals.json`, recorded with the new probe: 6 wall-clock intervals
    (the minimised and the raw case, the offsets printed, add() into the Irish offset of 1968-1971, a clone, a date part
    that lands in the last hour of DST in New York), each of which twig-rs got one hour wrong with the old probe's
    tree, and 4 controls without the mark (an unserialize()d copy, createFromDateString(), diff(), and a `new
    DateInterval()` without a time part). The probe itself is checked by
    `the_typed_data_marks_every_wall_clock_interval` in `crates/twig-fuzz/tests/oracle.rs` (needs Docker), which
    fails on an image built before T23.
  - The default image `twig-oracle:3.31.1` still has the old probe: rebuild it once this is merged ("Running a
    round").
- `twig-fuzz replay` of the 4,841 vectors passed (4,816 after round 7, P44's 15 new ones and T23's 10).

## Vectors that stay marked

The only marked vectors are D2's 9 (`reference/deviations.md`, "Lone CR bytes in the generated PHP"), marked by design
because the diff cannot accept a different line. Under `tests/vectors/fuzz/`: `escaping/round2-cr-escape-lines.json`
(4, with 8 controls), `escaping/round3-d2-cr-escape-lines.json` (`\xd`: 2, minimised from `esc-9001-1578` and
`esc-9007-1471`, 2 controls), `errors/round3-d2-debug-cr-lines.json` (`debug` and an embed: 1, from
`errors-9006-1784-emb.div.cr`, 2 controls), `errors/known-mismatches.json` (`cr-debug-embed-line`) and
`whitespace/d2-cr-escape-lines.json` (`ws-d2-line-after-raw-cr-and-cr-escape`).

- The generators leave D2's inputs out unless `twig-fuzz generate --d2` asks for them (CR escapes in the literals of
  the escaping, callables and formats families, lone CRs with `debug` in the errors family). Rounds 4 to 7, run
  without it, had no D2 case.
- Raw CR bytes of a template are normalized before compiling and shift nothing (controls `round2-cr-control-raw-*`).
- Round 2's raw case `esc-7001-346` gets its CR from `trim(" \t\n\r\0\x0B")` (PHP's default trim list), and its
  error line moves from 8 to 9. Emulating that needs the line layout of the generated PHP (how many LFs Twig writes
  between a call and the next `// line N`), which twig-rs does not model. Revisit if real templates report it.
