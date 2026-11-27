//! The engine's checks of the native stack: [`twig_value::stack`] with a [`KnownStack`] of this crate, so that the
//! check (at every level of the parser, the node visitors, the code generator, the drop of syntax trees and the
//! units of the VM) reads a thread-local of its own crate, which is a few instructions, where another crate's
//! thread-local is a call.

use twig_value::stack::{KnownStack, RED_ZONE, ensure_stack_in, has_room_in};

thread_local! {
    /// What the engine's checks know about the thread's stack.
    static KNOWN: KnownStack = const { KnownStack::new() };
}

/// Runs `f` with at least [`RED_ZONE`] bytes of stack, on a heap-allocated segment when the thread's stack has less
/// left ([`twig_value::stack::ensure_sufficient_stack`]).
#[inline(always)]
pub(crate) fn ensure_sufficient_stack<R>(f: impl FnOnce() -> R) -> R {
    ensure_stack_in(&KNOWN, RED_ZONE, f)
}

/// Whether the thread's stack has at least [`RED_ZONE`] bytes left (no segment is allocated).
#[inline(always)]
pub(crate) fn has_room() -> bool {
    has_room_in(&KNOWN, RED_ZONE)
}
