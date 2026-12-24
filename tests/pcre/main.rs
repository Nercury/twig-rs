//! PCRE2 behind PHP's `preg_match()` against oracle vectors (feature `true-twig`).

#![cfg(feature = "true-twig")]

mod preg_match_vectors;
mod preg_quote_vectors;
mod threads;
