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
//! The code between two checks must fit into the red zone: one level of the recursions above takes at most about
//! 20 KiB in debug builds (a fifth of that in optimized builds), and code that needs more for a single step checks
//! for its own red zone with [`ensure_stack`] (PCRE2 compiles a pattern with up to 384 KiB of stack). Host code
//! called back from such a recursion (an object method, a filter of an extension) runs with at least about 200 KiB
//! of stack.
//!
//! Where PHP stops such a recursion with an error of its own (its stack limit checks, `zend.max_allowed_stack_size`),
//! the algorithm reproduces that error at the depth PHP reaches on the oracle; see `reference/deviations.md`.

use std::cell::Cell;

/// The stack a level guarantees to the code that runs until the next check: [`ensure_sufficient_stack`] moves to a
/// new segment when less is left.
pub const RED_ZONE: usize = 256 * 1024;

/// The size of the stack segments allocated when a thread's stack runs low.
pub const SEGMENT_SIZE: usize = 1024 * 1024;

/// How far apart two estimates of the limit of one stack may be (they differ by the distance between the probe and
/// `stacker`'s own stack pointer, which depends on the caller).
const SAME_STACK: usize = 16 * 1024;

thread_local! {
    /// What is known about the stack the thread runs on: the lowest address it may use (`stacker`'s limit, rounded
    /// up by the distance between the probe and `stacker`'s stack pointer) and the highest probe seen on it.
    /// `(0, 0)` until the first check, and on a new segment until the first check there.
    static KNOWN: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

/// Runs `f` with at least [`RED_ZONE`] bytes of stack: in place when the current stack has that much left, else on
/// a new segment of [`SEGMENT_SIZE`] bytes.
#[inline(always)]
pub fn ensure_sufficient_stack<R>(f: impl FnOnce() -> R) -> R {
    ensure_stack(RED_ZONE, f)
}

/// Runs `f` with at least `red_zone` bytes of stack: in place when the current stack has that much left, else on a
/// new segment of [`SEGMENT_SIZE`] bytes (of `red_zone` and [`RED_ZONE`] together when that is more).
#[inline(always)]
pub fn ensure_stack<R>(red_zone: usize, f: impl FnOnce() -> R) -> R {
    let probe = probe();
    let (limit, top) = KNOWN.with(Cell::get);
    if probe <= top && probe >= limit.saturating_add(red_zone) {
        f()
    } else {
        grow(red_zone, f)
    }
}

/// The address of a local of the caller: the stack pointer, give or take the caller's frame.
#[inline(always)]
fn probe() -> usize {
    let marker = 0u8;
    (&raw const marker) as usize
}

/// The slow path of [`ensure_stack`]: asks `stacker` how much stack is left, remembers it, and runs `f` in place or
/// on a new segment.
#[cold]
#[inline(never)]
fn grow<R>(red_zone: usize, f: impl FnOnce() -> R) -> R {
    let probe = probe();
    match stacker::remaining_stack() {
        Some(remaining) if remaining >= red_zone => {
            let estimate = probe.saturating_sub(remaining);
            KNOWN.with(|known| {
                let (limit, top) = known.get();
                known.set(if top != 0 && limit.abs_diff(estimate) <= SAME_STACK {
                    // the same stack, seen from another caller or from higher up
                    (limit.max(estimate), top.max(probe))
                } else {
                    (estimate, probe)
                });
            });
            f()
        }
        _ => {
            let restore = Restore(KNOWN.with(Cell::get));
            stacker::grow(SEGMENT_SIZE.max(red_zone + RED_ZONE), move || {
                // the segment is learnt by the first check that runs on it
                KNOWN.with(|known| known.set((0, 0)));
                let result = f();
                drop(restore);
                result
            })
        }
    }
}

/// Puts back what was known about the stack a segment was allocated from, also when the closure unwinds.
struct Restore((usize, usize));

impl Drop for Restore {
    fn drop(&mut self) {
        KNOWN.with(|known| known.set(self.0));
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
}
