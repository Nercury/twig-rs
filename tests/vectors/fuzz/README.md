# Fuzz regression vectors

Mismatches between twig-rs and Twig 3.31.1 on PHP 8.5.13 that differential fuzzing found (`research/fuzzing.md`; the
fuzzer itself was retired on 2026-12-23) or that a bug report did, minimised, with the result the PHP oracle recorded.
`tests/fuzz_regressions.rs` replays every `*.json` file in this directory and its subdirectories without Docker.

## Format

```json
{
  "description": "what the file covers",
  "vectors": [
    {"id": "round-precision-1",
     "note": "optional free text",
     "case": {"id": "round-precision-1", "env": "plain", "templates": {"index.twig": "{{ 2.5|round }}"}},
     "oracle": {"id": "round-precision-1", "kind": "twig", "ok": true, "output": "3",
                "deprecations": [], "diagnostics": []},
     "known_mismatch": {"reason": "round() of halves (src/extension/runtime/misc/...)",
                        "signature": "output:changed"}}
  ]
}
```

- `case` is an oracle "twig" case (protocol at the top of `research/php-oracle/runner.php`) and must use
  `"env": "plain"`. Data is `data_json`, or `data_php` together with the typed tree the oracle returned for it. It may
  set Lexer options (`"lexer"`).
- `oracle` is the oracle's result for that case, unchanged. For `data_php` cases it must contain the fields
  `"typed_data": true` makes the oracle add (`data`, `state`, `data_diagnostics`, `data_deprecations`): twig-rs
  rebuilds the data from them. A `clock` field (`"clock": true`, which the recorder sets) makes twig-rs render with the
  oracle's "now".
- `known_mismatch` (optional) marks a vector that still differs. `reason` says what is wrong and where; `signature`
  is the mismatch signature when it was recorded (informational: the replay reports a changed signature but does not
  fail on it).

## Rules

- A vector without `known_mismatch` must replay identically: output bytes, error class and message, template name,
  line and column, previous errors, deprecations and diagnostics. Only the deviations `tests/replay` knows from
  `reference/deviations.md` are accepted (`, called in <file> on line N` suffixes, closure names with file and line,
  `var_dump()` object handles, also in the `string(N)` length of a dumped string that holds a dump, lossy non-UTF-8
  messages and template names, and a warning PHP raised while compiling the template class under a filesystem cache,
  which silences it, where twig-rs raises it when the expression runs).
- A vector with `known_mismatch` must still mismatch. A fix makes the test fail until the marker is removed, which
  turns the vector into a plain regression test (a ratchet, like `tests/twig/known-failures.txt`).
- `python -I research/php-oracle/tools/record-vectors.py <batch.json> --out <vectors.json>` records a batch of cases
  (needs Docker). Give each file a topic name (`expressions.json`, `filters/round.json`, ...) and keep it below ~5 MB. Mark
  what still differs `known_mismatch` by hand, with the diagnosis.
- A fuzz round's files (`<family>/round<N>-<topic>.json`) hold the minimised vector of a cluster, oracle-recorded
  variants and controls that match. The controls are unmarked on purpose: a fix must keep them matching. The vectors
  of an accepted deviation the diff cannot accept stay marked by design (D2's 9, listed in `research/fuzzing.md`,
  which also describes how rounds are run).
- Never edit `oracle` by hand: `record-vectors.py --refresh <file> --id ID` runs the case through the oracle again and
  replaces only its result. A vector recorded before the oracle learned something new about the data (for example the
  `props` of date objects in the typed tree) gets it that way.
