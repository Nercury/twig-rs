//! The value model and the PHP builtins against oracle vectors.

mod array_builtins;
mod calls;
#[cfg(feature = "true-twig")]
mod charset_basic;
mod compare;
#[cfg(feature = "true-twig")]
mod crosscheck;
mod dumps;
mod format;
mod math;
mod objects;
mod operators;
mod string_calls;
mod support;
mod vectors;
