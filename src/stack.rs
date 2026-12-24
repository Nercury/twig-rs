//! The engine's checks of the native stack: [`crate::value::stack`] with a [`KnownStack`] of this crate, so that the
//! check (at every level of the parser, the node visitors, the code generator, the drop of syntax trees and the
//! units of the VM) reads a thread-local of its own crate, which is a few instructions, where another crate's
//! thread-local is a call.

use crate::value::stack::{KnownStack, RED_ZONE, ensure_stack_in, has_room_in};

thread_local! {
    /// What the engine's checks know about the stack the thread runs on.
    static KNOWN: KnownStack = const { KnownStack::new() };
}

/// Runs `f` with at least [`RED_ZONE`] bytes of stack: in place on a stack segment that has that much left, else on
/// a segment of its own ([`crate::value::stack::ensure_sufficient_stack`]).
#[inline(always)]
pub(crate) fn ensure_sufficient_stack<R>(f: impl FnOnce() -> R) -> R {
    ensure_stack_in(&KNOWN, RED_ZONE, f)
}

/// Whether the thread runs on a stack segment with at least [`RED_ZONE`] bytes left (no segment is allocated; on a
/// thread's own stack it does not).
#[inline(always)]
pub(crate) fn has_room() -> bool {
    has_room_in(&KNOWN, RED_ZONE)
}
