//! Stack growth for recursive algorithms.
//!
//! A Rust stack overflow aborts the whole process, so a recursion whose depth comes from a template, its data or
//! the host must never run out of stack: comparing, dumping or dropping nested arrays, and in the twig engine the
//! parser, the node visitors, the code generator and the nested calls of the VM. Each level of such a recursion runs
//! through [`ensure_sufficient_stack`]: on a stack known to have at least [`RED_ZONE`] bytes left, the level runs
//! where it is (a check of a few instructions); else it runs on a stack segment of [`SEGMENT_SIZE`] bytes allocated
//! on the heap. A recursion is then bounded by memory instead of by the thread's stack, on any thread, whatever its
//! stack size.
//!
//! Only a segment is a stack known to have room: std cannot tell how much of a thread's own stack is left. The
//! first level that checks on a thread's own stack therefore moves to a segment, and what it calls runs there. A
//! thread keeps the segment it used last, so the move takes about 25 nanoseconds from the second time on, and at
//! most [`SEGMENT_SIZE`] bytes of memory stay with a thread that has checked.
//!
//! The `corosensei` crate allocates the segments and switches to them in inline assembly: no C compiler and no
//! assembler run at build time. On a target it has no stack switching for (wasm32, Windows on ARM, PowerPC, s390x,
//! ...) every level runs where it is, on the thread's stack, and nothing bounds the recursions that have no other
//! way to go on.
//!
//! The code between two checks must fit into the red zone: it takes at most about 12 KiB in debug builds (a level of
//! nested `for` tags in the parser; a quarter of that in optimized builds), and code that needs more for a single
//! step checks for its own red zone with [`ensure_stack`] (PCRE2 compiles a pattern with up to 384 KiB of stack).
//! Host code called back from such a recursion (an object method, a filter of an extension) runs with at least about
//! 200 KiB of stack.
//!
//! A check compares the address of a local with the segment the thread runs on, which it keeps in a thread-local
//! [`KnownStack`]. A thread-local is cheap to read only in the crate that defines it (other crates call an
//! accessor), so a crate whose own recursions check the stack keeps a `KnownStack` of its own and checks with
//! [`ensure_stack_in`]: the twig engine does. What a `KnownStack` knows stays true while the segment's memory
//! exists; when a segment is freed, every `KnownStack` that has checked forgets what it knew.
//!
//! Where PHP stops such a recursion with an error of its own (its stack limit checks, `zend.max_allowed_stack_size`),
//! the algorithm reproduces that error at the depth PHP reaches on the oracle; see `reference/deviations.md`.

use std::cell::Cell;
use std::sync::Mutex;
use std::thread::LocalKey;

/// The stack a level guarantees to the code that runs until the next check: [`ensure_sufficient_stack`] moves to a
/// new segment when less is left.
pub const RED_ZONE: usize = 256 * 1024;

/// The size of the stack segments.
pub const SEGMENT_SIZE: usize = 1024 * 1024;

/// What a crate's checks know about the stack the thread runs on, kept in a thread-local of that crate:
///
/// ```
/// use twig::value::stack::{KnownStack, RED_ZONE, ensure_stack_in};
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
    /// The segment the last check ran on: the lowest address it may use and the address above its highest; `(0, 0)`
    /// while nothing is known.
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

/// The `KnownStack`s that have checked (one per crate): they forget what they know when a segment is freed.
static REGISTERED: Mutex<Vec<&'static LocalKey<KnownStack>>> = Mutex::new(Vec::new());

/// Runs `f` with at least [`RED_ZONE`] bytes of stack: in place on a segment that has that much left, else on a
/// segment of [`SEGMENT_SIZE`] bytes of its own.
#[inline(always)]
pub fn ensure_sufficient_stack<R>(f: impl FnOnce() -> R) -> R {
    ensure_stack_in(&KNOWN, RED_ZONE, f)
}

/// Runs `f` with at least `red_zone` bytes of stack: in place on a segment that has that much left, else on a
/// segment of [`SEGMENT_SIZE`] bytes of its own (of `red_zone` and [`RED_ZONE`] together when that is more).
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
    if !segment::SWITCHES {
        return f();
    }
    let probe = probe();
    let (limit, end) = known.with(|known| known.range.get());
    if probe < end && probe >= limit.saturating_add(red_zone) {
        f()
    } else {
        grow(known, red_zone, probe, f)
    }
}

/// Whether the current stack is known to have at least [`RED_ZONE`] bytes left (no segment is allocated): for an
/// algorithm that recurses while that is cheap and takes another way otherwise.
#[inline(always)]
pub(crate) fn has_room() -> bool {
    has_room_in(&KNOWN, RED_ZONE)
}

/// Whether the current stack is known to have at least `red_zone` bytes left, with the [`KnownStack`] of the
/// calling crate (no segment is allocated). On a thread's own stack it is not, and never on a target without stack
/// switching.
#[inline(always)]
pub fn has_room_in(known: &'static LocalKey<KnownStack>, red_zone: usize) -> bool {
    if !segment::SWITCHES {
        return false;
    }
    let probe = probe();
    let (limit, end) = known.with(|known| known.range.get());
    (probe < end && probe >= limit.saturating_add(red_zone)) || learn(known, red_zone, probe)
}

/// Forgets what every [`KnownStack`] knows on this thread, so that the next check finds out again. A check tells a
/// stack it does not know by its addresses, so code that switches stacks by itself (its own coroutines) need not
/// call this.
pub fn forget_known_stacks() {
    let registered = REGISTERED.lock().unwrap_or_else(|e| e.into_inner());
    for known in registered.iter() {
        known.with(|known| known.range.set((0, 0)));
    }
}

/// The address of a local of the caller: the stack pointer, give or take the caller's frame.
#[inline(always)]
fn probe() -> usize {
    let marker = 0u8;
    (&raw const marker) as usize
}

/// The slow path of [`ensure_stack_in`] at the caller's `probe`: runs `f` in place when the thread runs on a segment
/// with room, which `known` then remembers, and on a segment of its own otherwise.
#[cold]
#[inline(never)]
fn grow<R>(
    known: &'static LocalKey<KnownStack>,
    red_zone: usize,
    probe: usize,
    f: impl FnOnce() -> R,
) -> R {
    if learn(known, red_zone, probe) {
        f()
    } else {
        segment::run(SEGMENT_SIZE.max(red_zone.saturating_add(RED_ZONE)), f)
    }
}

/// Whether `probe` lies on the segment the thread runs on, with `red_zone` bytes below it: `known` then remembers
/// the segment, so that the next check there is a fast one.
#[cold]
#[inline(never)]
fn learn(known: &'static LocalKey<KnownStack>, red_zone: usize, probe: usize) -> bool {
    register(known);
    match segment::current(probe) {
        Some((limit, end)) if probe >= limit.saturating_add(red_zone) => {
            known.with(|known| known.range.set((limit, end)));
            true
        }
        _ => false,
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

/// The stack segments, on the targets the `corosensei` crate can switch stacks on (the same condition selects the
/// dependency in `Cargo.toml`).
#[cfg(all(
    any(unix, windows),
    any(
        target_arch = "x86_64",
        target_arch = "x86",
        all(target_arch = "aarch64", not(windows)),
        all(target_arch = "arm", not(windows), not(target_vendor = "apple")),
        target_arch = "riscv64",
        target_arch = "riscv32",
        target_arch = "loongarch64",
    ),
))]
mod segment {
    use super::SEGMENT_SIZE;
    use corosensei::stack::{DefaultStack, Stack};
    use std::cell::Cell;

    /// Whether the target has stack switching.
    pub(super) const SWITCHES: bool = true;

    thread_local! {
        /// The segment the thread runs on: the lowest address it may use and the address above its highest;
        /// `(0, 0)` on the thread's own stack.
        static CURRENT: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
        /// The segment of [`SEGMENT_SIZE`] bytes the thread ran on last, kept for the next time it needs one (and
        /// freed with the thread).
        static SPARE: Cell<Option<Memory>> = const { Cell::new(None) };
    }

    /// The segment the thread runs on, if `probe`, an address on the stack the caller runs on, lies on it: not on
    /// the thread's own stack, and not on a stack someone else switched to.
    pub(super) fn current(probe: usize) -> Option<(usize, usize)> {
        let (limit, end) = CURRENT.get();
        (limit <= probe && probe < end).then_some((limit, end))
    }

    /// Runs `f` on a segment of `size` bytes. A panic of `f` unwinds through the segment and on into the caller.
    pub(super) fn run<R>(size: usize, f: impl FnOnce() -> R) -> R {
        let mut segment = Segment::new(size);
        let stack = &mut segment
            .memory
            .as_mut()
            .expect("a segment holds its memory until it drops")
            .0;
        let end = stack.base().get();
        // the highest `size` bytes are the ones that may be used: guard pages lie below them
        let _outer = Outer(CURRENT.replace((end - size, end)));
        corosensei::on_stack(stack, f)
    }

    /// The memory of a segment. When it is freed its addresses may become another stack's, so the checks forget
    /// what they know.
    struct Memory(DefaultStack);

    impl Drop for Memory {
        fn drop(&mut self) {
            super::forget_known_stacks();
        }
    }

    /// A segment while something runs on it.
    struct Segment {
        memory: Option<Memory>,
        /// Whether it has the size of the segment a thread keeps.
        keep: bool,
    }

    impl Segment {
        fn new(size: usize) -> Self {
            let keep = size == SEGMENT_SIZE;
            // the thread-local is gone while the thread's other thread-locals are destroyed: a new segment then
            let spare = if keep {
                SPARE.try_with(Cell::take).ok().flatten()
            } else {
                None
            };
            let memory = spare.unwrap_or_else(|| {
                Memory(DefaultStack::new(size).unwrap_or_else(|error| {
                    panic!("allocating a stack segment of {size} bytes failed: {error}")
                }))
            });
            Segment {
                memory: Some(memory),
                keep,
            }
        }
    }

    impl Drop for Segment {
        fn drop(&mut self) {
            if self.keep {
                let memory = self.memory.take();
                // the segment the thread kept before is freed here, and this one if the thread-local is gone
                let _ = SPARE.try_with(move |spare| spare.set(memory));
            }
        }
    }

    /// Puts back the segment the thread ran on before (also when `f` unwinds).
    struct Outer((usize, usize));

    impl Drop for Outer {
        fn drop(&mut self) {
            CURRENT.set(self.0);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::super::{ensure_sufficient_stack, has_room, probe};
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
        fn only_a_segment_is_known_to_have_room() {
            std::thread::spawn(|| {
                assert_eq!(current(probe()), None);
                assert!(!has_room());
                let (on_segment, room) = ensure_sufficient_stack(|| (current(probe()), has_room()));
                let (limit, end) = on_segment.expect("the check moved to a segment");
                assert_eq!(end - limit, SEGMENT_SIZE);
                assert!(room);
                // back on the thread's own stack, and the thread kept the segment
                assert_eq!(current(probe()), None);
                assert!(!has_room());
                let again = ensure_sufficient_stack(|| current(probe()));
                assert_eq!(again, on_segment);
            })
            .join()
            .unwrap();
        }

        #[test]
        fn a_stack_someone_else_switched_to_is_not_taken_for_a_segment() {
            let levels = std::thread::spawn(|| {
                ensure_sufficient_stack(|| {
                    // the checks know a segment with room now; 4 MiB of recursion follow on a stack of 64 KiB
                    // they know nothing about
                    let small = DefaultStack::new(64 * 1024).expect("a stack");
                    corosensei::on_stack(small, || depth(1_000))
                })
            })
            .join()
            .unwrap();
            assert_eq!(levels, 1_000);
        }
    }
}

/// Without stack switching: every level runs where it is and no stack is known to have room, so an algorithm with
/// another way to go on than recursion takes that one.
#[cfg(not(all(
    any(unix, windows),
    any(
        target_arch = "x86_64",
        target_arch = "x86",
        all(target_arch = "aarch64", not(windows)),
        all(target_arch = "arm", not(windows), not(target_vendor = "apple")),
        target_arch = "riscv64",
        target_arch = "riscv32",
        target_arch = "loongarch64",
    ),
)))]
mod segment {
    /// Whether the target has stack switching.
    pub(super) const SWITCHES: bool = false;

    pub(super) fn current(_probe: usize) -> Option<(usize, usize)> {
        None
    }

    pub(super) fn run<R>(_size: usize, f: impl FnOnce() -> R) -> R {
        f()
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
                // the thread is back on its own stack: what the checks kept while unwinding does not mislead them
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
    fn a_known_stack_forgets_a_segment_that_is_freed() {
        /// About 4 KiB per level; checks with `LATE` for the first time at the bottom, on the second segment, which
        /// is freed when the first one comes back to the thread.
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
