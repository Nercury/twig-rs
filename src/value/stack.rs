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
//! A check compares the address of a local with the segment the thread runs on, which a thread-local names. So it tells
//! any other stack by its addresses, also one that host code switched to by itself (its own coroutines).
//!
//! Where PHP stops such a recursion with an error of its own (its stack limit checks, `zend.max_allowed_stack_size`),
//! the algorithm reproduces that error at the depth PHP reaches on the oracle; see `reference/deviations.md`.

/// The stack a level guarantees to the code that runs until the next check: [`ensure_sufficient_stack`] moves to a
/// new segment when less is left.
pub const RED_ZONE: usize = 256 * 1024;

/// The size of the stack segments.
pub const SEGMENT_SIZE: usize = 1024 * 1024;

/// Runs `f` with at least [`RED_ZONE`] bytes of stack: in place on a segment that has that much left, else on a
/// segment of [`SEGMENT_SIZE`] bytes of its own.
#[inline(always)]
pub fn ensure_sufficient_stack<R>(f: impl FnOnce() -> R) -> R {
    ensure_stack(RED_ZONE, f)
}

/// Runs `f` with at least `red_zone` bytes of stack: in place on a segment that has that much left, else on a
/// segment of [`SEGMENT_SIZE`] bytes of its own (of `red_zone` and [`RED_ZONE`] together when that is more).
#[inline(always)]
pub fn ensure_stack<R>(red_zone: usize, f: impl FnOnce() -> R) -> R {
    if !segment::SWITCHES || segment::has_room(red_zone) {
        f()
    } else {
        segment::run(SEGMENT_SIZE.max(red_zone.saturating_add(RED_ZONE)), f)
    }
}

/// Whether the thread runs on a segment with at least [`RED_ZONE`] bytes left (no segment is allocated): for an algorithm
/// that recurses while that is cheap and takes another way otherwise. On a thread's own stack it is not known to have
/// them, and never on a target without stack switching.
#[inline(always)]
pub(crate) fn has_room() -> bool {
    segment::has_room(RED_ZONE)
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
        static SPARE: Cell<Option<DefaultStack>> = const { Cell::new(None) };
    }

    /// Whether the caller runs on the thread's segment and has at least `red_zone` bytes of it left: not on the thread's
    /// own stack, and not on a stack someone else switched to.
    #[inline(always)]
    pub(super) fn has_room(red_zone: usize) -> bool {
        let marker = 0u8;
        // the stack pointer, give or take the caller's frame
        let probe = (&raw const marker) as usize;
        let (limit, end) = CURRENT.get();
        probe < end && probe >= limit.saturating_add(red_zone)
    }

    /// Runs `f` on a segment of `size` bytes. A panic of `f` unwinds through the segment and on into the caller.
    #[cold]
    #[inline(never)]
    pub(super) fn run<R>(size: usize, f: impl FnOnce() -> R) -> R {
        let mut segment = Segment::new(size);
        let stack = segment
            .memory
            .as_mut()
            .expect("a segment holds its memory until it drops");
        let end = stack.base().get();
        // the highest `size` bytes are the ones that may be used: guard pages lie below them
        let _outer = Outer(CURRENT.replace((end - size, end)));
        corosensei::on_stack(stack, f)
    }

    /// A segment while something runs on it.
    struct Segment {
        memory: Option<DefaultStack>,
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
                DefaultStack::new(size).unwrap_or_else(|error| {
                    panic!("allocating a stack segment of {size} bytes failed: {error}")
                })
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
        use super::super::ensure_sufficient_stack;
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
                assert_eq!(CURRENT.get(), (0, 0));
                assert!(!has_room(0));
                let ((limit, end), room) =
                    ensure_sufficient_stack(|| (CURRENT.get(), has_room(super::super::RED_ZONE)));
                assert_eq!(end - limit, SEGMENT_SIZE);
                assert!(room);
                // back on the thread's own stack, and the thread kept the segment
                assert_eq!(CURRENT.get(), (0, 0));
                assert!(!has_room(0));
                assert_eq!(ensure_sufficient_stack(|| CURRENT.get()), (limit, end));
            })
            .join()
            .unwrap();
        }

        #[test]
        fn a_stack_someone_else_switched_to_is_not_taken_for_a_segment() {
            let levels = std::thread::spawn(|| {
                ensure_sufficient_stack(|| {
                    // the thread runs on a segment with room; 4 MiB of recursion follow on a stack of 64 KiB that
                    // the checks know nothing about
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

    pub(super) fn has_room(_red_zone: usize) -> bool {
        false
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
}
