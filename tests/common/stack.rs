//! Threads for tests of deep nesting. (`tests/stack_limit.rs` has what happens on small threads where the stack cannot
//! grow.)

#![allow(dead_code)]

use twig::value::stack::{GROWS, with_stack_size};

/// `size` where the stack grows, else as much as the deepest cases need (on 32-bit targets that would be more than
/// there is).
pub fn size_for(size: usize) -> usize {
    match GROWS {
        true => size,
        false if usize::BITS > 32 => 4 << 30,
        false => 1 << 30,
    }
}

/// Runs `f` on a thread of 1 MiB, or of [`size_for`] it, which then says so.
pub fn on_small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let size = size_for(1 << 20);
    std::thread::Builder::new()
        .stack_size(size)
        .spawn(move || with_stack_size(size - (1 << 16), f))
        .unwrap()
        .join()
        .unwrap()
}
