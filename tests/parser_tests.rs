//! Tests of the syntax tree, the extension registry and the parser: ports of Twig 3.31.1's
//! `tests/ExpressionParserTest.php` (TWIG/tests/), the expression probes of `reference/twig/syntax.md` §9, and oracle
//! vectors (`tests/vectors/parser/`).

mod common;
mod parser;
#[path = "common/stack.rs"]
mod small_stack;
