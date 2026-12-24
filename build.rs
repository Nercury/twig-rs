//! Compiles the vendored PCRE2 when the `true-twig` feature is on; without it there is nothing to build.

#[cfg(feature = "true-twig")]
#[path = "build/pcre2.rs"]
mod pcre2;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    #[cfg(feature = "true-twig")]
    pcre2::build();
}
