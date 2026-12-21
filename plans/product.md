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
`axum-minimal`, `axum`, `actix-web`; research/frameworks.md). Open: a porting page for templates that come from PHP
Twig (what the default build does differently and what to change: the syntax of `matches` patterns, UTF-8 as the
only charset; the page is the closed list of roadmap phase 6), a template check helper or command (R11), a
playground (R12; PCRE2's C is what keeps `twig` from building for wasm32 today, research/pure-rust.md §2.3; once it
leaves the default build, wasm32 still needs a bound on recursion, because the stack segments cannot be switched to
there, and a clock, because three `SystemTime::now()` calls panic there), an MSRV policy sentence, optionally a
Rocket example.

## Quality

- Benchmarks (`criterion`, root `benches/`): parsing+compiling, rendering loops/inheritance/macros/escaping, compared
  over time; a one-off comparison against PHP Twig through the oracle for the README.
- Profiling pass on the VM and `twig-value` hot paths, with the fixture suite and fuzz vectors as the safety net: two
  passes are done (`research/benchmarks/README.md`: what changed, before/after numbers, the remaining hot spots).
- No hosted CI for now (owner's decision): the local check list in `reference/conventions.md` (stable, MSRV 1.88,
  all features, docs, `cargo deny check`) replaces it.
- Build time and size (research/pure-rust.md §4): the debug build of `twig-timelib`'s generated scanner (overflow
  checks; step 2 of the simplification in the roadmap), `cc`'s `parallel` feature for PCRE2's 28 C files (12 s of a
  clean debug build), `regex` without its Unicode features (the lexer builds every pattern with `unicode(false)`:
  472 KB of a release binary), criterion 0.8's `alloca.c` in the dev graph, and the 35 integration test binaries of
  `twig` (470 s of compile units, 597 MB).

## Licensing of the default build

The default build is permissively licensed. glibc's exact `iconv()` (code that follows glibc's LGPL sources) is the
opt-in crate `twig-iconv` (LGPL-2.1-or-later), which twig's `glibc-iconv` feature makes the default iconv backend of
environments (`EnvironmentOptions::iconv_backend` sets one explicitly). Without it, environments use twig-value's
clean-room converter (`charset_basic`: the Unicode charsets, ASCII, ISO-8859-1, every single-byte charset of glibc
(218 tables, EBCDIC and ISO 646 included), the CJK multi-byte charsets (SJIS, CP932, EUC-JP, EUC-JP-MS, GBK, GB18030,
EUC-CN, BIG5, BIG5-HKSCS, EUC-KR, UHC, JOHAB, EUC-TW) and ISO-2022-JP, -JP-2 and -KR, 1,093 of glibc's 1,180 names,
all learned black-box from the oracle and compared with the Unicode Consortium's and WHATWG's mapping files; other
charsets throw twig-rs's "not supported" error, a deviation of the default build). Done.

`twig-iconv` goes (step 1 of the simplification in the roadmap). Measured in research/pure-rust.md §3.2: it adds 10 of
glibc's 1,180 names (IBM9448 and aliases, UNICODE, EUC-JISX0213, ISO-2022-JP-3, SHIFT_JISX0213) and 4 direct pairs
to the default build; both converters give the same results and diagnostics in 30,749,312 conversions over the 245
converters they share, and the clean-room one passes every `twig-iconv` oracle check it supports. Deleting it ends
the legal question (its port of PHP's ext/iconv layer is PHP-3.01 code in an LGPL crate, which the FSF regards as
incompatible) for the tree and every release; commits 6a1f100 to 2a37693, in which `twig-value` held the
glibc-following converter, are on `origin/master` and stay in the history.

Not planned: growing the clean-room converter (ISO-2022-CN, UTF-7, JIS X 0213, the EBCDIC double-byte codepages,
IBM932/943, ISO_6937 and its kin). No template, `escape` call or project configuration of 55 public projects uses a
charset other than UTF-8 outside tests (research/pure-rust.md §3.4).

Owner's decision of 2026-12-21: UTF-8 is the only charset of the default build. The clean-room converter's legacy
tables (218 single-byte codepages, the CJK multi-byte charsets, ISO-2022) stay, compiled in by the `true-twig`
feature and selected by an environment (roadmap phase 6, "Simplification").

## Release

0.2.0 is prepared (versions, crates.io and docs.rs metadata, per-crate licence files and READMEs, `CHANGELOG.md`, the
README's installation section); `cargo package` builds the seven published crates, each far below crates.io's 10 MB
limit. Open:

- Publishing needs the owner's go. Settled: the owner holds the `twig` name on crates.io, the `twig-*` names were
  free on 2026-11-30, and the revived code is on `master` (the default branch; `revive` was fast-forwarded into it).
  The owner prefers to delay the secondary crates where possible, but crates.io requires every dependency of `twig`
  to be published: twig-unicode, twig-timelib, twig-pcre, twig-value and twig-date must go first; only twig-iconv
  (optional) can wait. Then `cargo publish` in dependency order (twig-unicode, twig-timelib, twig-pcre, twig-value,
  twig-date, twig), date the CHANGELOG entry, tag `v0.2.0`, and update the README's status bullet and installation
  section (`twig = "0.2"`) and twig-iconv's crate documentation.
- crates.io refuses dependencies that are not published, optional ones included: twig's `glibc-iconv` feature and
  its optional dependency go with `twig-iconv` (see the licensing section) before twig is published.
- Before publishing: steps 2 to 4 of the simplification in the roadmap (`matches` on the `regex` crate, UTF-8 as the
  only charset, PCRE2 and the legacy charsets behind the `true-twig` feature, the porting page). A change of the
  dialect of `matches` after a release changes what existing templates mean. `twig-pcre` is then an optional
  dependency and is still published before `twig`. The README's "needs a C compiler" line goes when PCRE2 has left
  the default build (`stacker`, the other reason for it, is replaced).
