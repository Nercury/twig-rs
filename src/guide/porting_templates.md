Porting templates from PHP: the closed list of what a template that works on PHP may have to change, and the
`true-twig` feature for templates that must not change.

# What to change

twig-rs renders templates as Twig does on PHP, with one exception that is a decision and not a bug: the patterns of the
`matches` operator are written in the [syntax of Rust's `regex` crate](https://docs.rs/regex/1/regex/#syntax) instead of
PCRE's. That needs no C library, and a pattern always runs in time linear in its subject, so an untrusted template cannot
stall a server with one.

A template without `matches` has nothing to change. With it, look at its patterns: `grep -rn ' matches ' templates/`.

# Regular expressions

The form is PHP's: delimiters and modifiers stay (`'/^[a-z]+$/i'`, `'{^\d+$}'`), and so do literals, classes, groups,
alternatives, quantifiers, `\d`, `\w`, `\s`, `\b`, `^` and `$`. PHP's errors about delimiters and modifiers are the same
too. [`RustRegex`] lists what the modifiers do.

**Refused.** A constant pattern with one of these fails when its template is loaded, with
`Regexp "…" passed to "matches" is not valid: Compilation failed: …`; a computed one fails when it runs.

| In PHP | Write instead |
|---|---|
| `(?=…)`, `(?!…)`, `(?<=…)`, `(?<!…)` | two tests: `x matches '/^\w+$/' and not (x matches '/^admin/')` |
| `\1`, `(?1)`, `(?(1)…)` | not a regular language: compare in the template, or add a [test](crate::guide::extending#filters-functions-and-tests) in Rust |
| `(?>…)` | `(?:…)` |
| a literal `{`: `/{{ x }}/` | `\{` |
| `{,3}` | `{0,3}` |
| a literal `[` in a class: `[[a]` | `[\[a]` |
| `[é]`, `\p{L}` without the `u` modifier | add `u` |
| `\Z` | `\n?\z` |
| `\h`, `\R`, `\N` | `[ \t]`, `(?:\r\n\|\n\|\r)`, `[^\n]` |
| `\e`, `\0`, `[\b]` | `\x1b`, `\x00`, `\x08` |
| `\Q…\E`, `(?#…)`, `(?'name'…)` | escape the characters, leave the comment out, `(?<name>…)` |
| a long repetition of a Unicode class: `/^\w{1,255}$/u` | `/^\w+$/u` and a test of `x\|length` |

**Different without an error.** These run and can give another answer:

| In PHP | Here | Write instead |
|---|---|---|
| `$` also matches before a line end that ends the subject: `"12\n" matches '/^\d+$/'` is true | only at the end (PHP's `D` modifier) | `\n?$` where that line end is wanted |
| `\<` and `\>` are the characters `<` and `>` | the start and the end of a word | `<` and `>` |
| `a++`, `a*+`, `a?+` never give back what they matched | the `+` repeats the group before it | the same without the last `+`, unless the pattern relies on it |
| `&&`, `--` and `~~` in a class are characters | operations on classes | `[a\&b]`, `[+\-]` |
| under `x`, a space or `#` in a class is a character | it is ignored, as outside of classes | `[\ a]`, `[\#]` |
| `(?R)` repeats the whole pattern | it is a flag about line ends | |
| `\v` is every vertical space | the vertical tab | `[\n\x0B\f\r]` |
| under `m`, `^` does not match after a line end that ends the subject | it does | |
| without `u`, a quantifier after `é` repeats its last byte | it repeats the character | |
| under `u`, `[[:alpha:]]` and the like know Unicode | ASCII only | `\p{L}`, `\p{N}`, `\p{P}` |
| under `u`, `\w` is a letter, a number, a non-spacing mark or connecting punctuation | also spacing marks and joiners, but not numbers such as `²` | |

# Templates that must not change

The `true-twig` feature compiles in PCRE2 10.44, the library PHP bundles, with PHP's `preg_match()` around it. Building
it needs a C compiler. The feature by itself changes nothing, so another crate that turns it on cannot change what your
templates mean; an environment uses PCRE2 when its options say so:

```toml
[dependencies]
twig = { git = "https://github.com/Nercury/twig-rs", features = ["true-twig"] }
```

```text
let env = Environment::with_options(loader, EnvironmentOptions::true_twig());
```

With it `matches` gives PHP's answers and PHP's messages, and has PHP's limits: a pattern that backtracks too much fails
with `Backtrack limit exhausted`, after as much work as PHP would do.

A host can also bring an engine of its own: implement [`RegexEngine`] and set
[`EnvironmentOptions::regex_engine`].

[`EnvironmentOptions::regex_engine`]: crate::EnvironmentOptions::regex_engine
[`RegexEngine`]: crate::runtime::RegexEngine
[`RustRegex`]: crate::runtime::RustRegex
