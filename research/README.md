# Research

Investigation projects and ongoing investigation notes. Conclusions that turn into facts move to `reference/`;
decisions move to `plans/` and then into code.

| Item | Purpose |
|---|---|
| [php-oracle/](php-oracle/) | Docker image with PHP 8.5.13 + Twig 3.31.1 that renders templates, evaluates PHP expressions, runs fixtures and Twig's own PHPUnit suite. The source of truth for behaviour. |
| [fuzzing.md](fuzzing.md) | Differential fuzzing against the oracle (`crates/twig-fuzz`): how a round is run and triaged, what the six rounds of roadmap phase 5 found, the vectors that stay marked and the harness's open gaps. |
| [benchmarks/](benchmarks/) | Criterion results against PHP Twig 3.31.1 (with and without OPcache/JIT) on the same Docker host, before/after the profiling passes, how to re-run the comparison, remaining hot spots. |
| [timelib-port/](timelib-port/) | How timelib 2022.17 was ported to pure Rust (re2rust scanners, embedded timezonedb), the C differential harness against PHP's own timelib, coverage and status. |
| [stack.md](stack.md) | The native stack each recursion takes per level (parser, visitors, code generator, VM, value algorithms) before and after the stack growth, measured with `stack-probe/`, and what PHP does at the same depths. |
| [size.md](size.md) | Inputs within every limit that cost far more time or memory in twig-rs than in PHP (adversarial hunts on the stack branch), PHP's numbers for the same inputs, the causes and fixes, and the costs that remain because Twig has them too. |
| [pure-rust.md](pure-rust.md) | What is C or other native code (PCRE2, `stacker`), what a pure-Rust build would need (the pure-Rust PCRE2 ports and other regex routes measured against the oracle vectors, stack growth and its alternatives), and a ledger of exactness that could be given up, by tier, with what each removal costs (2026-12), checked against 14,122 templates of 55 public projects. |
| [onboarding.md](onboarding.md) | Documentation, onboarding and errors of twig-rs against minijinja, Tera, Askama, handlebars, liquid, Sailfish, Maud and upon (2026-11): a newcomer walkthrough with verbatim outputs, friction points, prioritised recommendations, draft migration sections. |
| [frameworks.md](frameworks.md) | How Rust template engines integrate with axum, actix-web, Rocket, Loco and others (state, dev reload, embedding, async, errors, request helpers), twig-rs's gaps, an axum prototype, and the proposal for framework examples. |
| [rust-ecosystem.md](rust-ecosystem.md) | Crate survey (2026-11), minijinja VM design notes and lessons for the LLTL VM, Rust 2026 conventions, toolchain and PCRE2 build checks. |
