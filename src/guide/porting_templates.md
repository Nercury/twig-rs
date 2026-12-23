Porting templates from PHP: the closed list of what a template that works on PHP may have to change, and the
`true-twig` feature for templates that must not change.

# What to change

twig-rs renders templates as Twig does on PHP, with two exceptions that are decisions and not bugs:

- the patterns of the `matches` operator are written in the
  [syntax of Rust's `regex` crate](https://docs.rs/regex/1/regex/#syntax) instead of PCRE's. That needs no C library, and a
  pattern always runs in time linear in its subject, so an untrusted template cannot stall a server with one;
- UTF-8 is the only charset.

To find the places: `grep -rnE ' matches |convert_encoding' templates/`, and look for `escape` or `e` with a second
argument. A template without them has nothing to change.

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

# Charsets

Templates, data and output are UTF-8.

| In PHP | Here | Instead |
|---|---|---|
| the `charset` option of the environment set to anything but UTF-8 | no template loads: `The charset "ISO-8859-1" of the environment is not supported by twig-rs: …` | keep templates and data in UTF-8 and convert what goes out in Rust |
| `s\|escape('html', 'ISO-8859-1')` | `iconv(): conversion of charset "ISO-8859-1" is not supported by twig-rs` | `s\|escape('html')` |
| `s\|convert_encoding('UTF-8', 'ISO-8859-1')`, `s\|convert_encoding('UTF-16', 'UTF-8')` | the same error | convert the data in Rust before it reaches the template, or the output after it left |
| `s\|convert_encoding('UTF-8//IGNORE', 'UTF-8')` | as in PHP: drops what is not UTF-8 | |

# Templates that must not change

The `true-twig` feature compiles in PCRE2 10.44, the library PHP bundles, with PHP's `preg_match()` around it, and a
converter for 1,093 of the 1,180 charset names `iconv()` knows on glibc. Building it needs a C compiler. The feature by
itself changes nothing, so another crate that turns it on cannot change what your templates mean; an environment uses
them when its options say so:

```toml
[dependencies]
twig = { git = "https://github.com/Nercury/twig-rs", features = ["true-twig"] }
```

```text
let env = Environment::with_options(loader, EnvironmentOptions::true_twig());
```

`matches` then gives PHP's answers and PHP's messages, and has PHP's limits: a pattern that backtracks too much fails
with `Backtrack limit exhausted`, after as much work as PHP would do.

A host can also bring its own: implement [`RegexEngine`] or [`IconvBackend`] and set
[`EnvironmentOptions::regex_engine`] or [`EnvironmentOptions::iconv_backend`].

[`EnvironmentOptions::iconv_backend`]: crate::EnvironmentOptions::iconv_backend
[`EnvironmentOptions::regex_engine`]: crate::EnvironmentOptions::regex_engine
[`IconvBackend`]: crate::runtime::IconvBackend
[`RegexEngine`]: crate::runtime::RegexEngine
[`RustRegex`]: crate::runtime::RustRegex
