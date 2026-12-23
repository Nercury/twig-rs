//! Replays recorded oracle cases: the cases and results, the twig-rs runner, the diff with the deviations of
//! `reference/deviations.md`, and the vector files. The tests that use it compile it in with `#[path]`.

pub mod case;
pub mod diff;
pub mod factory;
pub mod json;
pub mod result;
pub mod run;
pub mod vectors;
