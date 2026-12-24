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
//! assembler run at build time.
//!
//! # Targets without stack switching
//!
//! On wasm32, Windows on ARM, PowerPC, s390x, MIPS and others ([`GROWS`] is `false`) there is no other stack to go on
//! with, so the recursions end instead. The first check takes the thread to have 768 KiB left ([`with_stack_size`]
//! says how much it is), the checks below it count what is used, and when less than [`RED_ZONE`] is left, a recursion
//! that can fail does: a template that nests too deep does not compile, template calls and algorithms over nested
//! values throw. What cannot fail goes on for half of the red zone and then gives up: a walk over the syntax tree or
//! a lookup in chained loaders makes what needs its result fail, `Debug` writes `..`, and a drop leaves the value to be
//! freed when the stack is free again, at the latest at the end of the template call or drop it was in.
//!
//! What was asked for on such a stack may be wrong even if it is not an error: a loader of the host can translate the
//! error, or take it for "no such template". So the thread remembers that there was one, and the engine asks loaders
//! and source policies through a function that fails then, whatever they answered, and keeps nothing of it.
//!
//! On wasm a program can only see the part of the stack that holds locals with an address; the calls are on a stack of
//! the engine that runs it. So there every level counts for 1 KiB more than its locals take, and one of a drop for 3.
//!
//! The code between two checks must fit into the red zone: it takes at most about 12 KiB in debug builds (a level of
//! nested `for` tags in the parser; a quarter of that in optimized builds), and code that needs more for a single
//! step checks for its own red zone with [`ensure_stack`] (PCRE2 compiles a pattern with up to 384 KiB of stack).
//! Host code called back from such a recursion (an object method, a filter of an extension) runs with at least about
//! 200 KiB of stack; where the stack cannot grow the `Drop` of a host's type and `exists()` of a loader have about
//! 120 KiB.
//!
//! A check compares the address of a local with the segment the thread runs on, which a thread-local names. So it tells
//! any other stack by its addresses, also one that host code switched to by itself (its own coroutines); where the
//! stack cannot grow, a coroutine has to say what it has with [`with_stack_size`].
//!
//! What the host's code nests by itself is its own concern: callbacks that call each other without a method of an
//! object ([`ObjectRef::invoke_method`](crate::value::object::ObjectRef::invoke_method)) or a closure in between,
//! chains of classes, default values of parameters, and environments held by each other's functions.
//!
//! Where PHP stops such a recursion with an error of its own (its stack limit checks, `zend.max_allowed_stack_size`),
//! the algorithm reproduces that error at the depth PHP reaches on the oracle; see `reference/deviations.md`.

/// The stack a level guarantees to the code that runs until the next check: [`ensure_sufficient_stack`] moves to a
/// new segment when less is left.
pub const RED_ZONE: usize = 256 * 1024;

/// The size of the stack segments.
pub const SEGMENT_SIZE: usize = 1024 * 1024;

/// Whether recursions grow the stack: the target has stack switching. Where it has none, they end when the stack of the
/// thread is used up (see the [module documentation](self)).
pub const GROWS: bool = segment::SWITCHES;

/// Runs `f` with at least [`RED_ZONE`] bytes of stack: in place on a segment that has that much left, else on a
/// segment of [`SEGMENT_SIZE`] bytes of its own. Where the stack cannot [grow](GROWS) `f` always runs in place.
#[inline(always)]
pub fn ensure_sufficient_stack<R>(f: impl FnOnce() -> R) -> R {
    ensure_stack(RED_ZONE, f)
}

/// Runs `f` with at least `red_zone` bytes of stack: in place on a segment that has that much left, else on a
/// segment of [`SEGMENT_SIZE`] bytes of its own (of `red_zone` and [`RED_ZONE`] together when that is more). Where the
/// stack cannot [grow](GROWS) `f` always runs in place.
#[inline(always)]
pub fn ensure_stack<R>(red_zone: usize, f: impl FnOnce() -> R) -> R {
    if segment::has_room(red_zone) || segment::is_low(RED_ZONE) {
        segment::level(f)
    } else {
        segment::run(SEGMENT_SIZE.max(red_zone.saturating_add(RED_ZONE)), f)
    }
}

/// Runs `f` on a thread that has `size` bytes of stack left, on a target without stack switching: its checks count with
/// that much instead of 768 KiB. A thread with less must say so to be safe, one with more can go deeper. Of the size
/// 256 KiB are kept in reserve ([`RED_ZONE`]): with less than 300 KiB hardly anything renders. Where the stack
/// [grows](GROWS) this only calls `f`.
///
/// What it says about the end of the stack holds for the thread from then on: values nested deep can also be dropped
/// after `f`, or when the thread ends.
///
/// On wasm there are two stacks: the one of the engine that runs the program, for calls (Node.js: 984 KiB, some engines
/// 512 KiB), and the one the program is linked with, for locals with an address (1 MiB unless the linker is told
/// otherwise, `-C link-arg=-zstack-size=...`). Give at most three quarters of the smaller one.
pub fn with_stack_size<R>(size: usize, f: impl FnOnce() -> R) -> R {
    segment::with_size(size, f)
}

/// Whether the thread runs on a segment with at least [`RED_ZONE`] bytes left (no segment is allocated): for an
/// algorithm that recurses while that is cheap and takes another way otherwise. On a thread's own stack it is not known
/// to have them, nor on wasm, where a recursion that is not counted level by level can go too deep.
#[inline(always)]
pub(crate) fn has_room() -> bool {
    !cfg!(target_family = "wasm") && segment::has_room(RED_ZONE)
}

/// Whether a recursion that can fail has to: less than [`RED_ZONE`] is left and there is no segment to go on with.
/// Always `false` where the stack [grows](GROWS).
///
/// The [`checked`] this runs in fails then, whatever becomes of the error: a loader of the host can translate it or
/// take it for "no such template".
#[inline(always)]
pub(crate) fn is_low() -> bool {
    let low = segment::is_low(RED_ZONE);
    if low {
        give_up();
    }
    low
}

/// The error of a recursion that ended because [`is_low`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct StackLimit;

impl StackLimit {
    /// The message, also of the errors it converts into.
    pub(crate) const MESSAGE: &'static str =
        "Maximum call stack size reached (twig-rs limit of targets without stack switching).";

    /// [`MESSAGE`](Self::MESSAGE) as the reason in another message, which adds the period.
    pub(crate) const REASON: &'static str =
        "Maximum call stack size reached (twig-rs limit of targets without stack switching)";
}

/// [`ensure_sufficient_stack`] for a recursion that can fail, which it does when the stack [is low](is_low).
#[inline(always)]
pub(crate) fn try_sufficient_stack<R, E: From<StackLimit>>(
    f: impl FnOnce() -> Result<R, E>,
) -> Result<R, E> {
    if is_low() {
        return Err(StackLimit.into());
    }
    ensure_sufficient_stack(f)
}

/// [`try_sufficient_stack`] for a function of the host. Where the stack grows, one the host calls by itself, with
/// nothing of the engine below, runs on the host's stack, which can have more room than a segment.
#[inline(always)]
pub(crate) fn call_host<R, E: From<StackLimit>>(f: impl FnOnce() -> Result<R, E>) -> Result<R, E> {
    if GROWS && !segment::has_room(0) {
        return f();
    }
    try_sufficient_stack(f)
}

/// Whether a recursion that cannot fail has to give up: less than half of [`RED_ZONE`] is left and there is no segment
/// to go on with. The rest of the red zone is for those that started while the stack was not low yet.
#[inline(always)]
pub(crate) fn is_critical() -> bool {
    segment::is_low(RED_ZONE / 2)
}

/// [`is_critical`] for a walk whose result is then wrong. Whoever uses the result has to run the walk through
/// [`checked`] and must not keep the result of one that gave up.
#[inline(always)]
pub(crate) fn gives_up() -> bool {
    let critical = is_critical();
    if critical {
        give_up();
    }
    critical
}

/// Makes the [`checked`] this runs in fail.
pub(crate) fn give_up() {
    segment::GAVE_UP.set(true);
}

/// [`ensure_sufficient_stack`] for a recursion that cannot fail: `fallback` when it [gives up](gives_up).
#[inline(always)]
pub(crate) fn sufficient_stack_or<R>(fallback: R, f: impl FnOnce() -> R) -> R {
    if gives_up() {
        return fallback;
    }
    ensure_sufficient_stack(f)
}

/// The result of `f`, or the error when something in it ended for lack of stack: a walk [gave up](gives_up), or there
/// was an error for it ([`is_low`]). What `f` returned can then be wrong, also when it is an error. What this runs in
/// fails as well.
pub(crate) fn checked<R>(f: impl FnOnce() -> R) -> Result<R, StackLimit> {
    /// Puts back what was known outside of `f`, with what a panic of `f` leaves.
    struct Outer(bool);
    impl Drop for Outer {
        fn drop(&mut self) {
            segment::GAVE_UP.set(segment::GAVE_UP.get() || self.0);
        }
    }
    if GROWS {
        return Ok(f());
    }
    let _outer = Outer(segment::GAVE_UP.replace(false));
    let result = f();
    if segment::GAVE_UP.get() {
        return Err(StackLimit);
    }
    Ok(result)
}

/// Whether a step that takes `size` bytes of stack can run: always where the stack [grows](GROWS), where
/// [`ensure_stack`] provides them.
pub(crate) fn has(size: usize) -> bool {
    let low = segment::is_low(size);
    if low {
        give_up();
    }
    !low
}

/// Drops `value`, which can hold values like it, as deep as a template or the host nests them: now, or with less than
/// half of [`RED_ZONE`] left and no segment to go on with as soon as the stack is free again, which is at the end of
/// the drop or of the [unit](pending) this runs in.
#[inline(always)]
pub(crate) fn drop_nested<T: 'static>(value: T) {
    if is_critical() {
        segment::drop_later(value);
    } else {
        let before = pending();
        ensure_sufficient_stack(move || segment::drop_now(value));
        drop_pending(before);
    }
}

/// How many values wait to be dropped: what [`drop_pending`] gets after a step that can add some.
#[inline(always)]
pub(crate) fn pending() -> usize {
    segment::pending()
}

/// Drops what [`drop_nested`] left since there were `before` values, unless the stack [is low](is_low). Older ones are
/// not touched: something the host's `drop` needs, such as a lock, can have been taken since they were left.
#[inline(always)]
pub(crate) fn drop_pending(before: usize) {
    if segment::pending() > before && !segment::is_low(RED_ZONE) {
        segment::drop_pending(before);
    }
}

/// The stack segments, on the targets the `corosensei` crate can switch stacks on (the same condition selects the
/// dependency in `Cargo.toml`).
#[cfg(all(
    not(twig_no_stack_switching),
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
        /// Whether a walk has given up: never.
        pub(super) static GAVE_UP: Cell<bool> = const { Cell::new(false) };
    }

    /// Whether the caller runs on the thread's segment and has at least `red_zone` bytes of it left: not on the
    /// thread's own stack, and not on a stack someone else switched to.
    #[inline(always)]
    pub(super) fn has_room(red_zone: usize) -> bool {
        let marker = 0u8;
        // the stack pointer, give or take the caller's frame
        let probe = (&raw const marker) as usize;
        let (limit, end) = CURRENT.get();
        probe < end && probe >= limit.saturating_add(red_zone)
    }

    #[inline(always)]
    pub(super) fn level<R>(f: impl FnOnce() -> R) -> R {
        f()
    }

    /// There always is a segment to go on with.
    #[inline(always)]
    pub(super) fn is_low(_red_zone: usize) -> bool {
        false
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

    pub(super) fn with_size<R>(_size: usize, f: impl FnOnce() -> R) -> R {
        f()
    }

    // nothing is ever low, so no drop waits
    #[inline(always)]
    pub(super) fn drop_now<T>(value: T) {
        drop(value);
    }

    pub(super) fn drop_later<T: 'static>(value: T) {
        drop(value);
    }

    #[inline(always)]
    pub(super) fn pending() -> usize {
        0
    }

    pub(super) fn drop_pending(_before: usize) {}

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

/// Without stack switching there is one segment: what the thread's own stack is taken to have left at the first check.
/// (`--cfg twig_no_stack_switching` selects this on any target, for tests.)
#[cfg(not(all(
    not(twig_no_stack_switching),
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
    use std::any::Any;
    use std::cell::{Cell, RefCell};
    use std::mem::ManuallyDrop;

    /// Whether the target has stack switching.
    pub(super) const SWITCHES: bool = false;

    /// The stack a thread is taken to have left at the first check, on a target without stack switching: the smallest
    /// usual stack (1 MiB: the main thread on Windows, wasm32) less 256 KiB for the host's code above the engine.
    const THREAD_STACK: usize = 768 * 1024;

    thread_local! {
        /// The part of the thread's stack the checks count with: its lowest address and the address of the first check;
        /// `(0, 0)` while no check is under way.
        static CURRENT: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
        /// How many levels run, on wasm: a program sees the stack its locals with an address are on, but not the one
        /// the engine that runs it keeps the calls on.
        #[cfg(target_family = "wasm")]
        static LEVELS: Cell<usize> = const { Cell::new(0) };
        /// Whether a walk that cannot fail has given up.
        pub(super) static GAVE_UP: Cell<bool> = const { Cell::new(false) };
        /// The values to drop when the stack is free again. It is never dropped itself: it is needed while the
        /// thread's other thread-locals are, and whoever adds a value sees to it that it is emptied.
        static LATER: ManuallyDrop<RefCell<Vec<Box<dyn Any>>>> =
            const { ManuallyDrop::new(RefCell::new(Vec::new())) };
        /// How many there are.
        static PENDING: Cell<usize> = const { Cell::new(0) };
        /// The lowest address of the thread's stack, if the host has said how much there is ([`with_size`]).
        static FLOOR: Cell<usize> = const { Cell::new(0) };
    }

    /// The stack pointer, give or take the frame of the caller.
    #[inline(always)]
    fn probe() -> usize {
        let marker = 0u8;
        let address = (&raw const marker) as usize;
        #[cfg(target_family = "wasm")]
        let address = address.saturating_sub(LEVELS.get() * WASM_LEVEL);
        address
    }

    /// What a level counts for on wasm besides the addresses of its locals. Measured (`research/stack.md`): with this
    /// much and three levels for a drop no recursion took more than 620 of the 984 KiB Node.js has for calls.
    #[cfg(target_family = "wasm")]
    const WASM_LEVEL: usize = 1024;

    /// Runs `f` as the next level.
    #[inline(always)]
    pub(super) fn level<R>(f: impl FnOnce() -> R) -> R {
        #[cfg(target_family = "wasm")]
        let _level = {
            LEVELS.set(LEVELS.get() + 1);
            Level
        };
        f()
    }

    /// A level, counted until it drops.
    #[cfg(target_family = "wasm")]
    struct Level;

    #[cfg(target_family = "wasm")]
    impl Drop for Level {
        fn drop(&mut self) {
            LEVELS.set(LEVELS.get() - 1);
        }
    }

    /// Whether at least `red_zone` bytes are left (`false` before the first check).
    #[inline(always)]
    pub(super) fn has_room(red_zone: usize) -> bool {
        let probe = probe();
        let (limit, end) = CURRENT.get();
        probe < end && probe >= limit.saturating_add(red_zone)
    }

    /// Whether less than `red_zone` bytes are left (`false` before the first check).
    #[inline(always)]
    pub(super) fn is_low(red_zone: usize) -> bool {
        let probe = probe();
        let (limit, end) = CURRENT.get();
        probe < end && probe < limit.saturating_add(red_zone)
    }

    /// Runs `f`, which asked for `size` bytes: the first check of the thread, or one that has less but is not low.
    #[inline(always)]
    pub(super) fn run<R>(_size: usize, f: impl FnOnce() -> R) -> R {
        if probe() < CURRENT.get().1 {
            return level(f);
        }
        let end = probe();
        let mut limit = end.saturating_sub(THREAD_STACK);
        // what the host has said about the thread holds after its call, too: values drop there
        let floor = FLOOR.get();
        if floor < end {
            limit = limit.max(floor);
        }
        enter((limit, end), || level(f))
    }

    #[inline(always)]
    pub(super) fn with_size<R>(size: usize, f: impl FnOnce() -> R) -> R {
        // in the frame of the caller: whatever `f` calls is below it
        let end = probe();
        let limit = end.saturating_sub(size);
        if CURRENT.get() == (0, 0) {
            FLOOR.set(limit);
        }
        enter((limit, end), f)
    }

    #[cold]
    #[inline(never)]
    fn enter<R>(range: (usize, usize), f: impl FnOnce() -> R) -> R {
        let range = CURRENT.replace(range);
        let _outer = Outer {
            range,
            // the first check of the thread leaves nothing behind
            pending: if range == (0, 0) { 0 } else { PENDING.get() },
        };
        f()
    }

    /// Drops what was left for later and puts back the range that was used before (also when `f` or a drop unwinds).
    struct Outer {
        range: (usize, usize),
        pending: usize,
    }

    impl Drop for Outer {
        fn drop(&mut self) {
            struct Range((usize, usize));
            impl Drop for Range {
                fn drop(&mut self) {
                    CURRENT.set(self.0);
                }
            }
            let _range = Range(self.range);
            // a panic of a drop while another one unwinds would end the process: the next check of the thread drops
            // them
            if PENDING.get() > self.pending && !std::thread::panicking() {
                drop_pending(self.pending);
            }
        }
    }

    /// Drops `value` now.
    #[inline(always)]
    pub(super) fn drop_now<T>(value: T) {
        // the drop of a host's type takes several calls per level that have few locals with an address
        #[cfg(target_family = "wasm")]
        let _levels = {
            LEVELS.set(LEVELS.get() + 2);
            [Level, Level]
        };
        drop(value);
    }

    /// Keeps `value` for [`drop_pending`].
    #[cold]
    pub(super) fn drop_later<T: 'static>(value: T) {
        LATER.with(|later| later.borrow_mut().push(Box::new(value)));
        PENDING.set(PENDING.get() + 1);
    }

    #[inline(always)]
    pub(super) fn pending() -> usize {
        PENDING.get()
    }

    /// Drops the values left for later but the first `before`, and those their drops leave: each time at least one
    /// level less. A panic of one of them leaves the others to what this was called in.
    #[cold]
    pub(super) fn drop_pending(before: usize) {
        while PENDING.get() > before {
            let value = LATER.with(|later| {
                let mut later = later.borrow_mut();
                let value = later.pop();
                if later.is_empty() {
                    // the thread-local is never dropped: its memory would stay with the process when the thread ends
                    *later = Vec::new();
                }
                value
            });
            PENDING.set(PENDING.get() - 1);
            drop(value);
        }
    }
}

/// Runs a test on a thread of 256 KiB; without stack switching on one of 4 GiB, as the depths of these tests need.
#[cfg(test)]
pub(crate) fn on_small_thread<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let size = match GROWS {
        true => 256 * 1024,
        false if usize::BITS > 32 => 4 << 30,
        false => 1 << 30,
    };
    std::thread::Builder::new()
        .stack_size(size)
        .spawn(move || with_stack_size(size - (1 << 16), f))
        .unwrap()
        .join()
        .unwrap()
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
        // 100,000 levels of about 4 KiB, 400 MB of stack
        assert_eq!(on_small_thread(|| depth(100_000)), 100_000);
    }

    #[test]
    fn a_panic_unwinds_to_the_thread() {
        fn down(n: usize) -> usize {
            if n == 0 {
                panic!("bottom");
            }
            let buf = std::hint::black_box([0u8; 4096]);
            let below = ensure_sufficient_stack(|| down(n - 1));
            std::hint::black_box(&buf);
            below + 1
        }
        let levels = on_small_thread(|| {
            let caught = std::panic::catch_unwind(|| down(10_000));
            assert!(caught.is_err());
            // the thread is back on its own stack: what the checks kept while unwinding does not mislead them
            depth(1_000)
        });
        assert_eq!(levels, 1_000);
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
        // about 600 KiB in one step
        let levels = on_small_thread(|| ensure_stack(SEGMENT_SIZE, || unchecked(150)));
        assert_eq!(levels, 150);
    }

    /// A recursion of about 4 KiB per level that ends with an error when the stack is low.
    fn limited(n: usize) -> Result<usize, usize> {
        struct Reached;
        impl From<StackLimit> for Reached {
            fn from(_: StackLimit) -> Self {
                Reached
            }
        }
        fn down(n: usize, reached: &mut usize) -> Result<(), Reached> {
            *reached += 1;
            if n == 0 {
                return Ok(());
            }
            let buf = std::hint::black_box([0u8; 4096]);
            let below = try_sufficient_stack(|| down(n - 1, reached));
            std::hint::black_box(&buf);
            below
        }
        let mut reached = 0;
        match down(n, &mut reached) {
            Ok(()) => Ok(reached),
            Err(Reached) => Err(reached),
        }
    }

    #[test]
    fn a_recursion_that_can_fail_ends_where_the_stack_cannot_grow() {
        let run = |size: usize, f: fn() -> Result<usize, usize>| {
            let thread = std::thread::Builder::new().stack_size(size).spawn(f);
            thread.unwrap().join().unwrap()
        };
        let deep = run(1 << 20, || limited(10_000));
        let known = run(8 << 20, || with_stack_size(7 << 20, || limited(500)));
        assert_eq!(known, Ok(501));
        if GROWS {
            assert_eq!(deep, Ok(10_001));
            return;
        }
        // of 768 KiB, 512 KiB are used, in levels of 4 to 9 KiB
        assert!(matches!(deep, Err(50..=128)), "{deep:?}");
        // the count starts over with the next first check
        assert_eq!(
            run(1 << 20, || limited(10_000).or_else(|_| limited(20))),
            Ok(21)
        );
    }

    #[test]
    fn what_cannot_fail_gives_up_and_is_reported() {
        fn count(n: usize) -> usize {
            if n == 0 {
                return 0;
            }
            let buf = std::hint::black_box([0u8; 4096]);
            let below = sufficient_stack_or(0, || count(n - 1));
            std::hint::black_box(&buf);
            below + 1
        }
        let thread = std::thread::Builder::new().stack_size(1 << 20).spawn(|| {
            let step = |n: usize| checked(|| count(n));
            (step(10).unwrap(), step(10_000).is_ok(), step(10).unwrap())
        });
        assert_eq!(thread.unwrap().join().unwrap(), (10, GROWS, 10));
    }

    #[test]
    fn nested_values_drop_in_the_end() {
        struct Nested(
            Option<Box<Nested>>,
            #[expect(dead_code, reason = "counts the values that are alive")] std::sync::Arc<()>,
        );
        impl Drop for Nested {
            fn drop(&mut self) {
                let buf = std::hint::black_box([0u8; 1024]);
                if let Some(inner) = self.0.take() {
                    drop_nested(inner);
                }
                std::hint::black_box(&buf);
            }
        }
        let alive = std::sync::Arc::new(());
        let mut value = Nested(None, std::sync::Arc::clone(&alive));
        for _ in 0..10_000 {
            value = Nested(Some(Box::new(value)), std::sync::Arc::clone(&alive));
        }
        let thread = std::thread::Builder::new()
            .stack_size(1 << 20)
            .spawn(move || drop(value));
        thread.unwrap().join().unwrap();
        assert_eq!(std::sync::Arc::strong_count(&alive), 1);
    }
}
