How it works: the pipeline from template source to output, and the modules of each stage.

The pipeline follows Twig's: the lexer ([`lexer`]) and the parser ([`parser`], [`token_parser`]) build a syntax
tree mirroring Twig's node classes ([`ast`]); node visitors check and transform it ([`visitor`]: correctness
checks, auto-escaping, the optimizer, the sandbox's checks); the code generator lowers it into a program of the
low-level template language ([`lltl`]) in Twig's compile order (node classes of extensions write their part with
[`lltl::Compiler`]); the virtual machine ([`vm`]) runs it with PHP's
value semantics ([`value`], the `twig-value` crate). The [`runtime`] ties it together: the [`Environment`] owns
the extensions ([`extension`]: the core filters, functions, tests and operators, escaping ([`escaper`]), the
sandbox, debug and string-loader extensions, and the host's), the globals, the loader ([`loader`]) and the loaded
templates; template composition (inheritance, blocks, macros, `include`, `embed`, `use`) and the sandbox
([`runtime::sandbox`]) run there. [`error`] holds the error model, [`source`] the template sources and
[`deprecation`] Twig's deprecation notices.

[`Environment`]: crate::Environment
[`ast`]: crate::ast
[`deprecation`]: crate::deprecation
[`error`]: crate::error
[`escaper`]: crate::escaper
[`lexer`]: crate::lexer
[`lltl::Compiler`]: crate::lltl::Compiler
[`lltl`]: crate::lltl
[`loader`]: crate::loader
[`parser`]: crate::parser
[`runtime::sandbox`]: crate::runtime::sandbox
[`runtime`]: crate::runtime
[`source`]: crate::source
[`token_parser`]: crate::token_parser
[`value`]: crate::value
[`vm`]: crate::vm
[`visitor`]: crate::visitor
[`extension`]: crate::extension
