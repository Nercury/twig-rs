//! Stack growth for recursive algorithms.
//!
//! A Rust stack overflow aborts the whole process, so a recursion whose depth comes from a template, its data or
//! the host must never run out of stack: comparing, dumping or dropping nested arrays, and in the twig engine the
//! parser, the node visitors, the code generator and the nested calls of the VM. Each level of such a recursion runs
//! through [`ensure_sufficient_stack`]: while the thread's stack has at least [`RED_ZONE`] bytes left, the level
//! runs where it is (a check of a few instructions); below that, it runs on a new stack segment of [`SEGMENT_SIZE`]
//! bytes allocated on the heap (the `stacker` crate: a fiber on Windows, `mmap` elsewhere), which is released when
//! it returns. A recursion is then bounded by memory instead of by the thread's stack, on any thread, whatever its
//! stack size.
//!
//! The code between two checks must fit into the red zone: it takes at most about 12 KiB in debug builds (a level of
//! nested `for` tags in the parser; a quarter of that in optimized builds), and code that needs more for a single
//! step checks for its own red zone with [`ensure_stack`] (PCRE2 compiles a pattern with up to 384 KiB of stack).
//! Host code called back from such a recursion (an object method, a filter of an extension) runs with at least about
//! 200 KiB of stack.
//!
//! A check compares the address of a local with the part of the thread's stack known to have room, which it keeps
//! in a thread-local [`KnownStack`] and learns from `stacker` the first time. A thread-local is cheap to read only in
//! the crate that defines it (other crates call an accessor), so a crate whose own recursions check the stack keeps
//! a `KnownStack` of its own and checks with [`ensure_stack_in`]: the twig engine does. Every `KnownStack` that has
//! checked is forgotten while a new segment runs, and restored when it returns.
//!
//! Where PHP stops such a recursion with an error of its own (its stack limit checks, `zend.max_allowed_stack_size`),
//! the algorithm reproduces that error at the depth PHP reaches on the oracle; see `reference/deviations.md`.

use std::cell::Cell;
use std::sync::Mutex;
use std::thread::LocalKey;

/// The stack a level guarantees to the code that runs until the next check: [`ensure_sufficient_stack`] moves to a
/// new segment when less is left.
pub const RED_ZONE: usize = 256 * 1024;

/// The size of the stack segments allocated when a thread's stack runs low.
pub const SEGMENT_SIZE: usize = 1024 * 1024;

/// How far apart two estimates of the limit of one stack may be (they differ by the distance between the probe and
/// `stacker`'s own stack pointer, which depends on the caller).
const SAME_STACK: usize = 16 * 1024;

/// What a crate's checks know about the stack the thread runs on, kept in a thread-local of that crate:
///
/// ```
/// use twig_value::stack::{KnownStack, RED_ZONE, ensure_stack_in};
///
/// thread_local! {
///     static KNOWN: KnownStack = const { KnownStack::new() };
/// }
///
/// fn depth(n: u32) -> u32 {
///     if n == 0 { 0 } else { ensure_stack_in(&KNOWN, RED_ZONE, || depth(n - 1)) + 1 }
/// }
///
/// assert_eq!(depth(100_000), 100_000);
/// ```
#[derive(Debug, Default)]
pub struct KnownStack {
    /// The lowest address the stack may use (`stacker`'s limit, rounded up by the distance between the probe and
    /// `stacker`'s stack pointer) and the highest probe seen on it; `(0, 0)` while nothing is known.
    range: Cell<(usize, usize)>,
    /// Whether the key of this thread-local is in [`REGISTERED`] (checked on this thread).
    registered: Cell<bool>,
}

impl KnownStack {
    /// Nothing known yet.
    pub const fn new() -> Self {
        KnownStack {
            range: Cell::new((0, 0)),
            registered: Cell::new(false),
        }
    }
}

thread_local! {
    /// The `KnownStack` of this crate's checks.
    static KNOWN: KnownStack = const { KnownStack::new() };
}

/// The `KnownStack`s that have checked (one per crate): forgotten while a new segment runs.
static REGISTERED: Mutex<Vec<&'static LocalKey<KnownStack>>> = Mutex::new(Vec::new());

/// Runs `f` with at least [`RED_ZONE`] bytes of stack: in place when the current stack has that much left, else on
/// a new segment of [`SEGMENT_SIZE`] bytes.
#[inline(always)]
pub fn ensure_sufficient_stack<R>(f: impl FnOnce() -> R) -> R {
    ensure_stack_in(&KNOWN, RED_ZONE, f)
}

/// Runs `f` with at least `red_zone` bytes of stack: in place when the current stack has that much left, else on a
/// new segment of [`SEGMENT_SIZE`] bytes (of `red_zone` and [`RED_ZONE`] together when that is more).
#[inline(always)]
pub fn ensure_stack<R>(red_zone: usize, f: impl FnOnce() -> R) -> R {
    ensure_stack_in(&KNOWN, red_zone, f)
}

/// [`ensure_stack`] with the [`KnownStack`] of the calling crate.
#[inline(always)]
pub fn ensure_stack_in<R>(
    known: &'static LocalKey<KnownStack>,
    red_zone: usize,
    f: impl FnOnce() -> R,
) -> R {
    let probe = probe();
    let (limit, top) = known.with(|known| known.range.get());
    if probe <= top && probe >= limit.saturating_add(red_zone) {
        f()
    } else {
        grow(known, red_zone, probe, f)
    }
}

/// Whether the current stack has at least [`RED_ZONE`] bytes left (no segment is allocated): for an algorithm that
/// recurses while that is cheap and takes another way when the stack runs low.
#[inline(always)]
pub(crate) fn has_room() -> bool {
    has_room_in(&KNOWN, RED_ZONE)
}

/// Whether the current stack has at least `red_zone` bytes left, with the [`KnownStack`] of the calling crate (no
/// segment is allocated).
#[inline(always)]
pub fn has_room_in(known: &'static LocalKey<KnownStack>, red_zone: usize) -> bool {
    let probe = probe();
    let (limit, top) = known.with(|known| known.range.get());
    (probe <= top && probe >= limit.saturating_add(red_zone))
        || has_room_slow(known, red_zone, probe)
}

#[cold]
#[inline(never)]
fn has_room_slow(known: &'static LocalKey<KnownStack>, red_zone: usize, probe: usize) -> bool {
    register(known);
    match stacker::remaining_stack() {
        Some(remaining) if remaining >= red_zone => {
            learn(known, probe, remaining);
            true
        }
        _ => false,
    }
}

/// Forgets what every [`KnownStack`] knows on this thread, so that the next check learns the stack again: for code
/// that switches stacks without these checks (its own coroutines, or `stacker` used directly) and then calls into
/// code that checks.
pub fn forget_known_stacks() {
    for known in registered() {
        known.with(|known| known.range.set((0, 0)));
    }
}

/// The address of a local of the caller: the stack pointer, give or take the caller's frame.
#[inline(always)]
fn probe() -> usize {
    let marker = 0u8;
    (&raw const marker) as usize
}

fn registered() -> Vec<&'static LocalKey<KnownStack>> {
    REGISTERED.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The slow path of [`ensure_stack_in`] at the caller's `probe`: asks `stacker` how much stack is left, remembers it
/// (up to the caller's probe, so that the next check from there is a fast one), and runs `f` in place or on a new
/// segment.
#[cold]
#[inline(never)]
fn grow<R>(
    known: &'static LocalKey<KnownStack>,
    red_zone: usize,
    probe: usize,
    f: impl FnOnce() -> R,
) -> R {
    register(known);
    match stacker::remaining_stack() {
        Some(remaining) if remaining >= red_zone => {
            learn(known, probe, remaining);
            f()
        }
        _ => {
            // every check learns the segment, and what they knew comes back with the thread's stack (also when the
            // closure unwinds)
            let restore = Restore(
                registered()
                    .into_iter()
                    .map(|known| (known, known.with(|known| known.range.replace((0, 0)))))
                    .collect(),
            );
            stacker::grow(SEGMENT_SIZE.max(red_zone + RED_ZONE), move || {
                let result = f();
                drop(restore);
                result
            })
        }
    }
}

/// Adds `known` to the registered `KnownStack`s (once per thread).
fn register(known: &'static LocalKey<KnownStack>) {
    if !known.with(|known| known.registered.replace(true)) {
        let mut registered = REGISTERED.lock().unwrap_or_else(|e| e.into_inner());
        if !registered.iter().any(|k| std::ptr::eq(*k, known)) {
            registered.push(known);
        }
    }
}

/// Remembers that the stack has `remaining` bytes left below the caller's `probe`. `stacker`'s stack pointer is below
/// the probe, so the estimated limit is a little above the real one.
fn learn(known: &'static LocalKey<KnownStack>, probe: usize, remaining: usize) {
    let estimate = probe.saturating_sub(remaining);
    known.with(|known| {
        let (limit, top) = known.range.get();
        known
            .range
            .set(if top != 0 && limit.abs_diff(estimate) <= SAME_STACK {
                // the same stack, seen from another caller or from higher up
                (limit.max(estimate), top.max(probe))
            } else {
                (estimate, probe)
            });
    });
}

/// Puts back what the checks knew about the stack a segment was allocated from.
struct Restore(Vec<(&'static LocalKey<KnownStack>, (usize, usize))>);

impl Drop for Restore {
    fn drop(&mut self) {
        // a KnownStack that checked for the first time on the segment knows the segment, which is about to be freed
        for known in registered() {
            if !self.0.iter().any(|(saved, _)| std::ptr::eq(*saved, known)) {
                known.with(|known| known.range.set((0, 0)));
            }
        }
        for (known, range) in &self.0 {
            known.with(|known| known.range.set(*range));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A recursion of about 4 KiB per level, checked at every level.
    fn depth(n: usize) -> usize {
        if n == 0 {
            return 0;
        }
        let buf = std::hint::black_box([0u8; 4096]);
        let below = ensure_sufficient_stack(|| depth(n - 1));
        std::hint::black_box(&buf);
        below + 1
    }

    #[test]
    fn deep_recursion_runs_on_a_small_thread() {
        // 100,000 levels of about 4 KiB, 400 MB of stack, on a thread of 256 KiB
        let handle = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(|| depth(100_000))
            .unwrap();
        assert_eq!(handle.join().unwrap(), 100_000);
    }

    #[test]
    fn a_panic_on_a_segment_unwinds_to_the_thread() {
        fn down(n: usize) -> usize {
            if n == 0 {
                panic!("bottom");
            }
            let buf = std::hint::black_box([0u8; 4096]);
            let below = ensure_sufficient_stack(|| down(n - 1));
            std::hint::black_box(&buf);
            below + 1
        }
        let handle = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(|| {
                let caught = std::panic::catch_unwind(|| down(10_000));
                assert!(caught.is_err());
                // what is known about the thread's stack was put back while unwinding
                depth(1_000)
            })
            .unwrap();
        assert_eq!(handle.join().unwrap(), 1_000);
    }

    #[test]
    fn a_big_red_zone_gets_a_bigger_segment() {
        /// About 4 KiB per level, without checks.
        fn unchecked(n: usize) -> usize {
            if n == 0 {
                return 0;
            }
            let buf = std::hint::black_box([0u8; 4096]);
            let below = unchecked(n - 1);
            std::hint::black_box(&buf);
            below + 1
        }
        // about 600 KiB in one step, on a thread of 256 KiB
        let handle = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(|| ensure_stack(SEGMENT_SIZE, || unchecked(150)))
            .unwrap();
        assert_eq!(handle.join().unwrap(), 150);
    }

    thread_local! {
        static OTHER: KnownStack = const { KnownStack::new() };
        static LATE: KnownStack = const { KnownStack::new() };
    }

    #[test]
    fn a_known_stack_first_used_on_a_segment_forgets_it() {
        /// About 4 KiB per level; checks with `LATE` for the first time at the bottom, on a segment.
        fn down(n: usize) -> (usize, usize) {
            if n == 0 {
                ensure_stack_in(&LATE, RED_ZONE, || ());
                return LATE.with(|known| known.range.get());
            }
            let buf = std::hint::black_box([0u8; 4096]);
            let range = ensure_sufficient_stack(|| down(n - 1));
            std::hint::black_box(&buf);
            range
        }
        let handle = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(|| {
                let on_segment = down(200);
                (on_segment, LATE.with(|known| known.range.get()))
            })
            .unwrap();
        let (on_segment, after) = handle.join().unwrap();
        assert_ne!(on_segment, (0, 0));
        assert_eq!(after, (0, 0));
    }

    /// A recursion that alternates between this crate's checks and another `KnownStack`.
    fn alternating(n: usize) -> usize {
        if n == 0 {
            return 0;
        }
        let buf = std::hint::black_box([0u8; 4096]);
        let below = if n.is_multiple_of(2) {
            ensure_sufficient_stack(|| alternating(n - 1))
        } else {
            ensure_stack_in(&OTHER, RED_ZONE, || alternating(n - 1))
        };
        std::hint::black_box(&buf);
        below + 1
    }

    #[test]
    fn checks_with_their_own_known_stacks_share_the_segments() {
        let handle = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(|| {
                // the segments of one crate's checks are learnt and forgotten by the other's
                let first = alternating(20_000);
                let second = alternating(20_000);
                forget_known_stacks();
                (first, second, alternating(1_000))
            })
            .unwrap();
        assert_eq!(handle.join().unwrap(), (20_000, 20_000, 1_000));
    }
}
