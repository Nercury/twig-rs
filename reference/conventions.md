# Code conventions

## Toolchain

- Build and test with `cargo +stable …` (the development machine defaults to nightly). Edition 2024,
  `rust-version = 1.88`.
- There is no hosted CI: every check runs locally, and all of them must pass before a commit is pushed:

  ```bash
  cargo +stable fmt --check
  cargo +stable clippy --workspace --all-targets --all-features -- -D warnings
  cargo +stable clippy -p twig -- -D warnings                 # what users build: no tests, no features of theirs
  cargo +stable test --workspace --all-features
  cargo +stable test -p twig                                   # the default build: no PCRE2
  cargo +stable test --workspace --no-default-features        # without serde and PCRE2
  # what targets without stack switching do (src/value/stack.rs), here with a target directory of its own
  RUSTFLAGS='--cfg twig_no_stack_switching' CARGO_TARGET_DIR=target/no-stack cargo +stable test --workspace --all-features
  RUSTDOCFLAGS=-Dwarnings cargo +stable doc --workspace --no-deps --all-features
  cargo +1.88 check --workspace --all-targets --all-features   # MSRV
  cargo +stable check --manifest-path research/timelib-port/dump/Cargo.toml
  cargo deny check                                               # licences, advisories (cargo install cargo-deny)
  cd examples-web && cargo +stable fmt --check && cargo +stable test && cargo +stable clippy --all-targets -- -D warnings
  ```

  `examples-web/` (the web framework examples) is a separate workspace with its own lock file and Rust 1.89: the last
  line checks it, and the main workspace's checks do not cover it.

  The default build must pass too: `cargo +stable test -p twig` and `cargo +stable clippy -p twig --all-targets`, without
  features. The comparisons with PHP use PCRE2 where it is compiled in; what differs without it is listed next to each
  (`REGEX_DIALECT`, `BUILD_KNOWN_FAILURES`). The test suite never needs Docker; only recording oracle vectors does.
- `unsafe` is denied except in `src/pcre`, which wraps the PCRE2 C library; a build without `true-twig` forbids it
  altogether.

## Modules and dependency direction

One package, `twig`, is published (owner's decision of 2026-12-23). What was once crates of their own are its modules:

```
engine (every other module of src/) ──► date ──► value
  │                                      └─────► timelib
  ├────► value
  ├────► unicode
  └ ─ ─► pcre (feature `true-twig`; needs a C compiler) ──► value

crates/twig-test-support (dev only) ──► twig ─ ─► twig-test-support in tests
```

- `value`, `unicode` and `timelib` use nothing of the engine or of each other, `date` only `value` and `timelib`, `pcre` only
  `value`. Only `value` is public; the few date types the public API needs are exported from `twig::runtime`.
- The tests in `tests/` reach the private modules through `twig::internals`, which exists with the feature `_internals`.
  `twig-test-support` turns it on, so every `cargo test` has it and no user's build does. What nothing but tests uses
  is dead code in a build without them (`cargo +stable clippy -p twig`); the private modules allow it there until it is
  deleted (plans/roadmap.md, phase 6).
- `twig-test-support` is a dev-dependency only (fixture DATA conversion, PHP test classes) and depends on `twig` itself.
- The project stays permissively licensed: never port LGPL code (glibc, libmbfl); derive behaviour from specifications,
  PHP-licensed sources and black-box oracle observations instead.
- Package names never contain "php" or "zend" (PHP License 3.01 clause 4, Zend Engine License). Module and function
  names may describe the PHP behaviour they reproduce.

## Porting upstream code

- A ported function's doc comment names what it mirrors, for example
  ``/// Port of `zend_compare()` (PHPSRC/Zend/zend_operators.c).`` or
  ``/// Twig: `CoreExtension::getAttribute()` (TWIG/src/Extension/CoreExtension.php).``
  Placeholders `TWIG` and `PHPSRC` are defined in `target.md`.
- Keep upstream's algorithm and evaluation order even when a "nicer" Rust version seems equivalent; equivalence must
  be shown by oracle vectors, not argued.
- Error, warning and deprecation texts are copied verbatim.

## Errors and diagnostics

- PHP exceptions (`TypeError`, `ValueError`, `DivisionByZeroError`, `ArgumentCountError`, `Error`, …) are returned as
  `Err` values that carry the PHP class and the verbatim message.
- PHP diagnostics that do not stop execution (`E_WARNING`, `E_NOTICE`, `E_DEPRECATED`, `E_USER_DEPRECATED`) are
  reported through an explicit diagnostics sink parameter, never printed and never dropped silently inside the
  library. The caller (ultimately the `Environment`) decides the policy.

## Tests and oracle vectors

- Unit tests live next to the code; cross-module tests in `tests/`.
- Oracle-generated expectations live in `tests/vectors/<area>/<topic>.json`. The oracle batch or PHP script that generates a vector file is committed next to it as
  `<topic>.gen.json` / `<topic>.gen.php`, and the test file's header says how to regenerate it
  (see `research/php-oracle/README.md`). Keep each vector file below ~5 MB.
- Upstream fixtures in `tests/twig/Fixtures` are never edited.

## Commits

One-line messages describing the change. No plans, worklogs or trailers in commit messages; plans live in `plans/`.
