# Product plan (roadmap phase 6)

Turns the engine into a library people can pick up. The parity rounds ran dry with fuzz round 6 (roadmap phase 5 is
done); nothing here may change template behaviour, except at the places the owner put on the closed list of
2026-12-21 (roadmap phase 6, "Simplification": the dialect of `matches` and the charsets of the default build).

## API ergonomics

Done (research/onboarding.md R13–R16): typed filters, functions and tests (`TwigFilter::typed` & co., PHP's
coercion of typed closure parameters), `Markup::html()`, root re-exports and `twig::prelude`, `add_extension()` taking
an extension by value, and `serde` as a default feature. Open: a derive macro for `Object`, once someone needs one (the
guide's hand-written `Object` and `ObjectBuilder` cover host objects). Changes here also update the guide
(`src/guide/`), the examples and the README.

## Documentation and onboarding

Done (research/onboarding.md R3, R5 to R10, 5.5, 5.6, 5.8 and 5.9): the README's first screen (installation costs, a
first template, templates on disk, struct data, links), the `twig::guide` module of doctested pages with a short
front page and the modules grouped, Twig's documentation linked as the syntax reference, the "what is included",
migration and editor tooling pages, development settings in the quick start, and the `errors`, `dev_reload`,
`embedded`, `symfony_shims` and `debug_dump` examples with an index, and the web framework examples (`examples-web/`:
`axum-minimal`, `axum`, `actix-web`; research/frameworks.md). Open: the charsets on the porting
page (`src/guide/porting_templates.md`, the closed list of roadmap phase 6; the patterns of `matches` are on it), a
template check helper or command (R11), a playground (R12; no C is in the way any more, but wasm32 still needs a bound
on recursion, because the stack segments cannot be switched to there, and a clock, because three `SystemTime::now()`
calls panic there), an MSRV policy sentence, optionally a
Rocket example.

## Quality

- Benchmarks (`criterion`, root `benches/`): parsing+compiling, rendering loops/inheritance/macros/escaping, compared
  over time; a one-off comparison against PHP Twig through the oracle for the README.
- Profiling pass on the VM and `twig-value` hot paths, with the fixture suite and fuzz vectors as the safety net: two
  passes are done (`research/benchmarks/README.md`: what changed, before/after numbers, the remaining hot spots).
- No hosted CI for now (owner's decision): the local check list in `reference/conventions.md` (stable, MSRV 1.88,
  all features, docs, `cargo deny check`) replaces it.
- Build time and size (research/pure-rust.md §4): `cc`'s `parallel` feature for PCRE2's 28 C files (12 s of a
  clean debug build), criterion 0.8's `alloca.c` in the dev graph, and the 35 integration test binaries of
  `twig` (470 s of compile units, 597 MB).

## Licensing and charsets

Everything in the tree is permissively licensed. The LGPL crate `twig-iconv` (glibc's exact `iconv()`) is deleted: the
clean-room converter of twig-value (`charset_basic`: the Unicode charsets, ASCII, every single-byte charset of glibc,
the CJK multi-byte charsets, ISO-2022-JP, -JP-2 and -KR, 1,093 of glibc's 1,180 names, learned black-box from the
oracle) agreed with it on every conversion both made (research/pure-rust.md §3.2). Commits 6a1f100 to 2a37693, in which
`twig-value` held a glibc-following converter, and the deleted crate stay in the history of `origin/master`.

Not planned: growing the clean-room converter (ISO-2022-CN, UTF-7, JIS X 0213, the EBCDIC double-byte codepages,
IBM932/943, ISO_6937 and its kin). No template, `escape` call or project configuration of 55 public projects uses a
charset other than UTF-8 outside tests (research/pure-rust.md §3.4).

Owner's decision of 2026-12-21: UTF-8 is the only charset of the default build. The clean-room converter's legacy
tables (218 single-byte codepages, the CJK multi-byte charsets, ISO-2022) stay, compiled in by the `true-twig`
feature and selected by an environment (roadmap phase 6, "Simplification").

## Release

0.2.0 is prepared (versions, crates.io and docs.rs metadata, licence files, `CHANGELOG.md`, the README's installation
section). Open:

- Publishing needs the owner's go: `cargo publish` of `twig`, date the CHANGELOG entry, tag `v0.2.0`, and update the
  README's status bullet and installation section (`twig = "0.2"`). The owner holds the name on crates.io.
- Before publishing: steps 1 and 2 of the simplification in the roadmap (UTF-8 as the only charset; the sub-crates as
  modules of `twig`, because they stay off crates.io and crates.io requires every dependency of a package to be on it).
  The package then has the licences of all of them in its `license` field and must stay below crates.io's 10 MB:
  the five crates' sources, PCRE2's C included, compress to about 1.8 MB beside the engine's 0.5 MB.
