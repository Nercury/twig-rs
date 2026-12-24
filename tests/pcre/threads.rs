//! Thread-safety and stack-usage checks for the vendored PCRE2 and the per-thread PHP state.

use std::sync::Arc;
use std::thread;

use twig::internals::pcre::pcre2::{Code, MatchData, compile_options};
use twig::internals::pcre::{Pcre, PregError, matches};
use twig::value::stack::GROWS;

#[test]
fn per_thread_state_matches_concurrently() {
    let jit = Pcre::new().jit_supported();
    let handles: Vec<_> = (0..8)
        .map(|t| {
            thread::spawn(move || {
                for i in 0..200 {
                    let subject = format!("item-{t}-{i}");
                    assert_eq!(matches(b"/^item-\\d+-\\d+$/", subject.as_bytes()), Ok(1));
                    if jit {
                        // Each thread has its own JIT stack (192 KiB), as each PHP thread does.
                        assert_eq!(
                            matches(b"/^(a|b)*$/", &b"a".repeat(6144))
                                .unwrap_err()
                                .message(b"x"),
                            b"Regexp \"x\" passed to \"matches\" failed: JIT stack limit exhausted."
                        );
                        assert_eq!(
                            twig::internals::pcre::preg_last_error(),
                            PregError::JitStackLimit
                        );
                        assert_eq!(matches(b"/^(a|b)*$/", &b"a".repeat(6143)), Ok(1));
                    }
                    assert_eq!(matches(b"/\\d/u", "٣".as_bytes()), Ok(1));
                    assert_eq!(twig::internals::pcre::preg_last_error(), PregError::NoError);
                }
            })
        })
        .collect();
    for h in handles {
        h.join().expect("thread panicked");
    }
}

#[test]
fn compiled_code_is_shared_between_threads() {
    let mut code = Code::compile(
        b"(\\w+)@(\\w+)",
        compile_options::UCP | compile_options::UTF,
        None,
    )
    .expect("compiles");
    code.jit_compile(1);
    let code = Arc::new(code);
    let handles: Vec<_> = (0..8)
        .map(|t| {
            let code = Arc::clone(&code);
            thread::spawn(move || {
                let mut md = MatchData::for_code(&code);
                for i in 0..500 {
                    let subject = format!("mail ü{t}@host{i}");
                    assert_eq!(code.match_at(subject.as_bytes(), 0, 0, &mut md, None), 3);
                    assert_eq!(md.group(1), Some((5, 7 + t.to_string().len())));
                }
            })
        })
        .collect();
    for h in handles {
        h.join().expect("thread panicked");
    }
}

/// Measured: 256 KiB overflows (Windows x64, PCRE2 at -O2), 384 KiB suffices; JIT compilation is the deepest part.
const STACK: usize = 512 * 1024;

#[test]
fn deepest_nesting_compiles_on_any_stack() {
    if !GROWS {
        return; // the limit is lower there, and the thread has to have what the engine expects
    }
    // pcre2_compile() and pcre2_jit_compile() run on a heap-allocated segment
    let result = thread::Builder::new()
        .stack_size(128 * 1024)
        .spawn(|| {
            let mut pcre = Pcre::new();
            let pattern = format!("/{}a{}/", "(".repeat(250), ")".repeat(250));
            pcre.preg_match(pattern.as_bytes(), b"a", &mut |_| {})
        })
        .expect("spawn")
        .join()
        .expect("thread panicked");
    assert_eq!(result, Some(1));
}

#[test]
fn deepest_nesting_compiles_on_a_small_stack() {
    // where the stack cannot grow the limit is lower, within the red zone
    let limit = if GROWS { 250 } else { 100 };
    // PARENS_NEST_LIMIT 250 bounds the recursion of pcre2_compile() and pcre2_jit_compile(), so the
    // deepest valid pattern needs a bounded amount of stack.
    let result = thread::Builder::new()
        .stack_size(if GROWS { STACK } else { 256 * 1024 })
        .spawn(move || {
            let mut pcre = Pcre::new();
            let pattern = format!("/{}a{}/", "(".repeat(limit), ")".repeat(limit));
            let ok = pcre.preg_match(pattern.as_bytes(), b"a", &mut |_| {});
            let pattern = format!("/{}a{}/", "(".repeat(limit + 1), ")".repeat(limit + 1));
            let mut warnings = Vec::new();
            let too_deep = pcre.preg_match(pattern.as_bytes(), b"a", &mut |d| {
                warnings.push(d.to_string())
            });
            (ok, too_deep, warnings)
        })
        .expect("spawn")
        .join()
        .expect("thread panicked");
    assert_eq!(result.0, Some(1));
    assert_eq!(result.1, None);
    assert_eq!(
        result.2,
        vec![format!(
            "preg_match(): Compilation failed: parentheses are too deeply nested at offset {}",
            limit + 1
        )]
    );
}

/// The JIT compiler recurses once for each copy of a counted group: up to 1.9 MiB of stack for a pattern that just fits
/// into PCRE2's limit of 64 KiB.
#[test]
fn counted_groups_compile_on_any_stack() {
    if !GROWS {
        return; // `tests/stack_limit.rs` has them there
    }
    for pattern in [
        "/(*sr:){0,4500}/",
        "/(*sr:a){0,3400}/",
        "/(?:a?|b?){4900}/",
        "/(?>a|b*){0,2000}c?/",
    ] {
        let result = thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(move || {
                let mut warnings = Vec::new();
                let result = Pcre::new().preg_match(pattern.as_bytes(), b"a", &mut |d| {
                    warnings.push(d.to_string())
                });
                (result, warnings)
            })
            .expect("spawn")
            .join()
            .expect("thread panicked");
        assert_eq!(result, (Some(1), Vec::new()), "{pattern}");
    }
}

/// A recursion saves all a pattern keeps on the JIT stack in one step, for which PCRE2 10.44 extends the stack by 8 KiB
/// whatever the size: with 600 repetitions it wrote below the stack.
#[test]
fn recursion_in_a_long_pattern_ends_at_the_jit_stack_limit() {
    for repetitions in [520, 600, 1000, 3000] {
        for subject in [3, 6, 400] {
            let mut pcre = Pcre::new();
            let pattern = format!("/a(?R)?{}/", "b*".repeat(repetitions));
            let subject = "a".repeat(subject);
            let result = pcre.preg_match(pattern.as_bytes(), subject.as_bytes(), &mut |_| {});
            match result {
                Some(matched) => assert_eq!(matched, 1),
                None => assert!(matches!(
                    pcre.last_error(),
                    PregError::JitStackLimit | PregError::BacktrackLimit
                )),
            }
        }
    }
}
