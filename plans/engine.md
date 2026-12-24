# Engine plan (roadmap phases 3–4)

How the visited AST becomes output. The engine is complete: the core VM, template composition, the sandbox runtime,
the node visitors and every bundled callable are in place and integrated (all 500 runnable fixture cases pass);
this file records the names and APIs the stages chose and the work that remains. Upstream citations live in the doc
comments of the code; deviations are listed in `reference/deviations.md`.

## Status

| Stage | State |
|---|---|
| 1. Core VM: LLTL + codegen + VM + `Environment` + every statement + every expression + `getAttribute` + argument binding + `Markup` + errors/lines | done |
| 2. Templates: inheritance, blocks, `parent()`, `block()`, traits, embed, include, `include()`/`include_only()`/`source()`/`template_from_string()`, macros and imports, `TemplateWrapper` block API, exception handling and line guessing across templates; sandbox runtime (policy, checker, `SandboxExtension`, `Sandbox`, `render_sandboxed()`) | done (`tests/engine.rs`: 1567 oracle cases in 18 topics, `tests/engine_api.rs`) |
| 3. Visitors: `EscaperNodeVisitor` (registered by `EscaperExtension`), `OptimizerNodeVisitor` (`OptimizerExtension`, registered by the `Environment`), `SandboxNodeVisitor` (`SandboxExtension`) | done (`tests/visitors.rs`: 551 + 1752 oracle cases) |
| 4. Loaders: `ArrayLoader`, `FilesystemLoader`, `ChainLoader` | done (`tests/loader_upstream.rs`, `tests/loader_vectors.rs`) |
| 5. Escaping strategies (`src/escaper`) and the `EscaperRuntime` of the environment | done (`tests/escaper.rs`, string-group vectors) |
| 6. Extension callables by group (strings, arrays, misc, template functions) | done (`tests/callables_*.rs`: 2413 oracle cases) |
| 7. Fixture suite through the `Environment` | 500 of 500 runnable cases (2 skipped by their CONDITION); the ratchet `tests/twig/known-failures.txt` is empty |

## Pipeline

```text
Environment::load(name)
  -> load_template_index: class key = loader cache key + "\0{debug}:{strict}:{use_yield}:{optimizations}"
  -> load_class(key, name, index): instance cache (key, `___N` appended for an embedded template)
       -> programs cache (one compiled file per class key): compile_source = ParseContext::parse_template
          (extension set: core, escaper, yield-not-ready, optimizer, + sandbox, the regex engine) -> lltl::compile
       -> init_runtime; construct (the compiled constructor): sandbox checker check, escaper runtime, traits
          (ensureTraitsAllowed, load + isTraitable + getBlocks + renamed blocks per trait)
  -> Arc<Template> (one per environment and class, shared between renders and threads)
  -> TemplateWrapper::{render, render_bytes, display, stream, render_block(_bytes), display_block, stream_block,
     has_block, block_names}
       -> VmState::new(env), Output::new(sink, flushes)
       -> runtime::composition::{yield_template, yield_block, has_block, block_names}
```

## LLTL (`src/lltl`)

- `Program` (one per template and per embedded template): `name`, `source`, `file` (`FileId`, shared by a template
  and its embedded templates), `constants`, `callables`, `units`, `body`, `blocks: [BlockDef {name, unit, line}]`,
  `macros: [MacroDef {name, unit, params: [MacroParam {name, default, explicit_default}], variadic, line}]`,
  `parent: Option<ParentDef::{Constant {name, line}, Dynamic {unit, line}}>` (the dynamic unit returns the loaded
  parent), `traits: [TraitDef {template, line, targets: [(block, alias)]}]`, `embedded_template(index)` (searched in
  the whole tree: nested embeds are numbered first, Twig numbers per file), `is_traitable()`,
  `default_escape_strategy()`, `security(): Option<SecurityLists {tags, filters, functions, tests}>` (the
  `CheckSecurityNode` of the sandbox visitor, names with first-use lines), `disassemble()`.
- `Unit {kind, code, lines: LineTable, locals}`; `UnitKind::{Body, Block(name), Macro(name), Parent, Arrow(params)}`.
- `runtimes()`: the `NodeRuntime` closures the code of node classes of extensions calls (`CallRuntime {runtime,
  argc}`: `[args...] -> [result]`, attributed to the line where the call starts).
- `LineTable`: run-length `(ip, line)` entries pushed only where `Compiler::addDebugInfo` writes a marker, in Twig's
  compile order. An instruction is attributed to the marker in effect where its PHP construct is attributed:
  - a function or static call: the line where the call starts (`emit_at(start)`);
  - a method call: the line of the method name, so `->unwrap()->yield(`/`->renderBlock(` after a template
    expression takes the marker in effect after it;
  - `yield from <generator>` (output-mode `block()`, include/embed/parent yields): the body runs on `YIELD_FROM`,
    whose line is where the statement ends; call-time checks (`CheckContext`) keep the call's line;
  - any other instruction (`emit()`): PHP's `CG(zend_lineno)` after the operands, the marker in effect at the last
    compiled token (`Codegen::php_marker`): `leaf()` after a token Twig's compiler writes, `folded()` after one PHP
    folds into a constant (`null`, `true`, a constant operation), which inside an array literal takes the literal's
    line;
  - the constants `zend_try_ct_eval_array()` folds in an outermost array literal: the literal's line, the line of
    the PHP node of its first value (`php::first_line()`); a value PHP's parser makes (a literal, a concatenation of
    literals), also as the chosen branch of a folded conditional (`? :`, `?:`, `??`), keeps the line it is written on
    (P35, `PhpModel::keeps_parsed_line()`). When the first value comes after a dynamic key (`(string) key => value`),
    the literal's line is known only once the key is compiled: the code in between carries a placeholder line
    (`DeferredLine`), which `Codegen::key_compiled()` replaces in the line table (`LineTable::replace_from()`);
  - the statements Twig writes after an expression without a marker of their own (the bookkeeping of `for` loops and
    the end of `with`, P36; a sequence destructuring assignment, P40): the marker in effect (`leaf()`), not the line
    a folded literal or code PHP skips left behind;
  - the conversion to bool of `TrueTest` (the operands of `and`, `or`, `xor` and `not`, the tests of `if`, `elseif`
    and `? :`, the left operand of `?:`): the marker in effect where `(($tmp = ` is written, before the operand's
    own markers (P37).
- Composition instructions (stack effects in `instr.rs`):
  - templates: `LoadTemplate {line, index}` (`$this->load()`), `SetParent`, `GetParent {this}`,
    `IncludeContext {merge}` (`CoreExtension::merge($context, vars)` / `toArray(vars)`), `CheckContext`
    (`array $context` of `yield()`), `YieldTemplate(YieldArgs::{Context, Empty, Given, Parent})`,
    `Block {op: BlockOp::{Yield, Render, Has}, template}`, `ParentBlock {name, render}`;
  - macros: `MacroNamespace {name, line}` (`$macros[name] ?? throwUninitializedMacroNamespace(line)`),
    `SelfMacroNamespace`, `TemplateMacroNamespace`, `SetMacroNamespace {name, global}`, `MacroCall {line}`,
    `MacroDefined`; a `{% from %}` macro variable (no name, `_vN` in Twig) gets the key `"\0_v<id>"`;
  - regions: `TryLoader {catch}` / `EndTry` (`ignore missing`), `SandboxStart {local}` / `SandboxEnd {local}`;
  - `CheckToString {spread, line}`.
- `render_sandboxed()` compiles like `RenderSandboxedFunction` (the literal `output_strategy` is checked and dropped).

### Instruction fusion

`lltl::fuse` rewrites every unit when the code generator finishes it (`Codegen::finish_unit`, so the code of node
classes of extensions written through `lltl::Compiler` is fused too), replacing frequent sequences with fused
instructions (`instr.rs`, "fused instructions"; the code generator never emits them):

- calls: `ArgsStart` (without context), the arguments each followed by `Arg`, `Call` → the arguments, `CallStack
  {callable, argc}` (the arguments come from the operand stack); then trailing `Const`s become its constant array
  (`consts`) and a following `Print` its `print` flag; a lenient or always-defined `LoadName` before a call of one
  stack argument → `CallName` (the auto-escaped print of a variable is one instruction). The VM calls the `escape`
  filter of the core runtime directly when its constant arguments bind as they are (`EscapeConstants`), and
  `CallName` passes it the variable where it is in the context, printing a value the filter returns unchanged
  without copying it;
- array literals: the constant prefix of a literal (`NewArray`, `Const`/`ArrayAppend`, `Const`/`Const`/`ArrayInsert`)
  becomes one constant array, built with the operations of those instructions, when building it cannot fail or
  report anything (no `NAN`, which the same-array shortcut of the comparisons would make observable);
- pairs: `LoadName` (lenient) or `Const` then `StoreName` → `CopyName`, `StoreConst`; `Const`, `NewArray`, `GetAttr`
  → `GetAttrConst`; `Const` then a binary operator → `BinaryConst`; a binary operator then `StoreName` →
  `BinaryStore`, and a lenient `LoadName` before a `BinaryStore` with a constant operand → `NameBinaryStore` (`{% set
  x = a + 1 %}`); a comparison then a conditional jump → `JumpIfCompare`; a `Jump` to the next instruction is removed,
  and jumps to a `Jump` are threaded.

The rewriting keeps every effect where it was: the instructions it removes can neither fail, report a diagnostic nor
run other code; two that can are fused only when they have the same line; a fused instruction takes the line of the
instruction it replaces that can fail (the call, the operator, the attribute read); the line table is rebuilt from
the lines of the remaining instructions and the last instruction of a unit is kept (the sandbox reads its line);
jumps are remapped, a jump to a removed instruction goes to the next remaining one only where that is the same, and
sequences with a jump target inside are not fused. `Program::disassemble()` shows the fused instructions.

## VM (`src/vm`)

- `VmState {env, frames, max_depth}` (template stack, depth limit, diagnostics sink, `host()` re-entry).
- `Frame {context, macros, blocks: Option<Blocks>, template, stack, locals, iterators, args, saved_macros,
  handlers, hints}` (`hints`: where the frame last found each variable in its context, 16 slots by key hash, checked
  first by `Array::get_prepared_hinted()`): `Frame::new(context, template, macros, blocks)` for compiled methods,
  `Frame::arrow(...)` without `$blocks` (PHP warns `Undefined variable $blocks` and the template method rejects
  `null`).
- `Handler::{Loader {catch, ...}, Sandbox {already}}`: `execute()` unwinds the regions of the unit on an exception
  (a `finally` runs, a `catch (LoaderError)` restores the frame, pushes `null` and continues).
- `step()` dispatches to one function per instruction group, so each frame stays small: template recursion (blocks,
  includes, macros) costs about 5 KiB of native stack per level in debug builds, 2 KiB in release (`research/stack.md`),
  on a stack that grows as needed (see "Native stack" below).
- `handle_exception(state, exception, handler_program)` and `guess()` port `Template::handleException()` /
  `Error::guess()`: the handler's file first, then the outer frames' files; traces innermost first.

## Native stack

A Rust stack overflow aborts the process, so no recursion whose depth comes from a template, its data or the host may
run out of stack (`research/stack.md` has the cost of each recursion per level and the measurements behind the
limits):

- `value::stack::ensure_sufficient_stack(f)` runs `f` in place on a stack segment that has at least 256 KiB left
  (a probe of a local's address against the segment's range cached per thread: a fraction of a nanosecond), else on a
  1 MiB segment of its own, allocated on the heap; `ensure_stack(red_zone, f)` asks for more. Only a segment counts as
  stack with room, because std cannot tell how much of a thread's own stack is left: the first check on a thread's own
  stack moves to a segment (about 25 ns: a thread keeps the segment it used last) and what it calls runs there. The
  `corosensei` crate allocates the segments and switches to them in inline assembly, so no C compiler or assembler
  runs at build time (`stacker`, which it replaced on 2026-12-21, needs one for `psm`); on targets it has no
  stack switching for, see the next item. The check reads one thread-local, the range of the segment the thread runs on,
  and there is no other state: until 2026-12-24 `src/value`, the engine and PCRE2's wrapper were three crates, and each
  kept a cache or segments of its own, because reading another crate's thread-local is a call (about 5 ns on Windows).
  The code between two checks takes at most about 12 KiB in debug builds (a level of nested `for` tags in the parser);
  PCRE2's compiler (up to 400 KiB) asks for 512 KiB, its JIT compiler for what the pattern can take.
- Without stack switching (wasm32, Windows on ARM, PowerPC, s390x, MIPS) there is one segment, the 768 KiB a thread is
  taken to have left at the first check (`with_stack_size()` says how many it has), and recursions end instead of
  moving on. The check is the same address probe; on wasm, where a program does not see the stack its calls are on,
  each level counts for 1 KiB on top and a level of a drop for 3. Three functions carry it, each the same as
  `ensure_sufficient_stack()` where the stack grows: `try_sufficient_stack()` for a recursion that can fail, which
  does with less than 256 KiB left; `sufficient_stack_or()` for one that cannot: with less than 128 KiB left it
  returns a fallback and sets a flag; `drop_nested()` for drops, which below 128 KiB leaves the value to be dropped by
  the next one that has room, at the end of a unit of the VM or of the first check. A new recursion takes the first it
  can.
- What a step says on a stack that ends can be wrong, also when it is an answer: a walk gave up, or a loader of the
  host translated the error, took it for "no such template" in `exists()`, or wrapped it. So every check that ends
  something raises a thread-local flag (`is_low()`, `gives_up()`, `has()`), and `stack::checked(f)` fails when it was
  raised in `f`, whatever `f` returned; what that runs in fails, too. Two rules follow. What needs the result asks
  through `checked()`: the parser, the code generator, every call of a loader, the source policy
  (`SecurityChecker::decide()`; `is_sandboxed()` answers yes when it is not known). And nothing that may come from
  such a step is kept. The error is never recognised by its message. The defects of the first two versions were all of
  this kind: a `ChainLoader` that remembered "no such template", and a path remembered as empty, for which a source
  policy took a sandboxed template for a trusted one.
- A drop that waits runs at the end of the drop or of the unit of the VM it was left in, or of the first check
  (`pending()` before, `drop_pending(before)` after): never in an unrelated drop, where the host or `ArrayObject` can
  hold a lock that the value's `Drop` takes. While a panic unwinds nothing is dropped late, as a second panic would
  end the process. After a panic of a late drop the others wait for the end of what surrounds it, at the latest of
  `with_stack_size()`.
- `with_stack_size()` also remembers where the thread's stack ends, for values that drop after it or with the thread.
  Methods and closures the host calls by itself, outside of a render, run on its stack where the stack grows
  (`call_host()`): it can have more room than a segment.
- Steps that take more than the red zone ask first: `stack::has(n)` before a pattern is compiled (`stack_needed()` of
  both engines). PCRE2's JIT compiler is off where the stack cannot grow: it recurses for each copy of a counted
  group, up to 1.9 MiB (33 bytes for each byte of the compiled pattern, `jit_compile_stack()`). `--cfg
  twig_no_stack_switching` builds all this for any target; the check list runs the suite with it, and
  `tests/stack_limit.rs` runs deep cases on 1 MiB of which 240 KiB are used, and small ones at every size of the stack
  around the limit, either way.
- Checked at every level: the parser (`subparse()`, `parse_expression()`), the node traverser and the visitors' own
  recursions (safe analysis, `escapeConditional()`, the sandbox's `wrapNode()`, ...), the code generator (`expr()`,
  `statement()`, constant expressions, embedded templates) and the PHP model (`fold()`, `first_line()`,
  `operand_kind()`, ...), the clone, comparison and dump of `Expr` and `Node` and their drop (in place while 256 KiB are
  left, else the subtree moves to a segment; they cannot be destructured any more: `into_kind()` takes them apart), the
  drop of `Program` (embedded programs), every unit the VM runs (`run_unit()`: bodies, parents, blocks, macros,
  includes, embeds, arrow functions, host callables calling back), the walks up the parents (`VmState::up_to_parent()`),
  nested block chains, trait loading, the sandbox's walk of printed values (`SecurityChecker::ensure_array()`,
  `do_ensure()`, `ensure_object()`: arrays and `Traversable`s nested by templates or the host), the SPL iterators of
  `filter` (`DualIterator::call()`), chained loaders, the drop of chained loaders and of previous errors
  (`twig::Error`), the check of embedded templates for PHP's parse errors; in src/value the comparisons,
  `var_dump`/`var_export`/`print_r`, `http_build_query`, serde, `Debug`, the drop of the last handle of an object,
  `IteratorAggregate` chains, the methods of objects (`invoke_method()`) and closures and nested `__toString()` calls
  (`std_cast()`). Nested arrays are freed recursively while
  256 KiB of stack are left and in a loop below (`ArrayData`'s drop, which moves every nested table to its worklist,
  shared or not, and empties a table when its last handle is popped); lineages of templates (`Template`'s drop,
  `Arc::into_inner()` up the resolved parents), nested block chains and chains of `PhpError`s are freed in loops;
  `json_encode` and `count(..., COUNT_RECURSIVE)` use explicit stacks.
- Limits: the parser's nesting limit (`DEFAULT_MAX_NESTING_LEVEL`, 10,000: recursion levels plus the levels of the
  trees it builds in loops) bounds the trees the passes after it walk; `max_depth` bounds the units the VM nests,
  counting those of the renders below on the thread (`VmState` starts its frames at the thread-local `RENDER_DEPTH`,
  which `enter()`/`leave()` keep and its drop restores, so that a host callable rendering from inside a render nests
  instead of starting over), and, separately, the walks up the parents (`up_to_parent()`, and the loops of the macro
  lookups through `check_parent_level()`); the value algorithms reproduce PHP's stack-limit errors at the oracle's
  depths (`MAX_COMPARE_DEPTH`, `MAX_IDENTICAL_DEPTH`, `MAX_ENCODE_NESTING`, `MAX_QUERY_DEPTH`, `MAX_VAR_DUMP_DEPTH`,
  `MAX_TO_STRING_DEPTH`: a thread-local count of the running `__toString()` calls).
- `tests/stack.rs` renders deep templates, recursion, values and host data on threads of 1 MiB; `tests/stack_runtime.rs`
  the sandbox's walks, iterator chains, `__toString()` chains, renders nested through the host, macro lookups up a
  cycle of parents, and the drops of shared arrays, lineages, block chains, chained loaders and error chains.
- Cost (`research/stack.md`, "Speed"): rendering shows none; compiling is 2-3% slower, about half of it the checks
  (some 13 per microsecond of compiling). Open: a cheaper check for the compiler's passes, e.g. the stack range kept
  in the parser, the traverser and the code generator (refreshed when a segment starts and restored after) instead of
  a thread-local; checking less often did not help measurably.

## Size

The sandbox renders untrusted templates, so time and memory must grow with a template's size no faster than in PHP
(`research/size.md` has the inputs, PHP's numbers and the remaining costs):

- Containers are hash tables where Twig's are PHP arrays: `ast::Nodes` keeps its next int key, finds a child of a
  list at its key's position and indexes names past 16 children; block tables and the blocks and traits of a
  template (`runtime::named_table::NamedTable`, `TraitBlocks`), embedded programs (an index by embed index per file)
  and template instances (by a `ClassId` of their class key, which holds the template code for an `ArrayLoader`) are
  found in constant time; the correctness visitor's root nodes are a set.
- The code generator compiles the argument nodes of a call themselves (`CallableArgumentsExtractor::bind_arguments()`),
  also in the array of a variadic callable (`VariadicArguments::into_parts()`), and `PhpModel` keeps what each
  expression folds to, by address (strings over 256 bytes are folded again when asked), folds a chain of `~` in one pass
  into one buffer, and does not fold the operands of `~` to find a constant array; the parser moves the arguments of
  `block()` and `attribute()` into their nodes and restores its state after a discarded part
  (`subparse_ignore_unknown_twig_callables()`) from a checkpoint and an undo log of the changes to macros and imports. A
  chain of 16 `~` or more compiles to its first concatenation, a `StringCast` of the right operand of each level above
  it and one `ConcatStrings` that joins them, as PHP's `ZEND_CONCAT` extends its left operand in place
  (`CONCAT_CHAIN_MIN`, `ConcatLink`).
- Values: the recursion guards of a comparison are a set past 16 levels; `var_dump` and `http_build_query` stop at
  128 MiB of output with PHP's memory-limit error.
- `tests/scaling.rs` compiles and renders inputs far beyond where a quadratic cost shows, within a deadline.
- Open, mirroring Twig: trees Twig copies at each level grow exponentially (nested `default`, `??`, `?:`, sandboxed
  subscripts); sharing subtrees or compiling the sandbox's second node once would make them linear in code size.
  Quadratic in PHP too: the token injection of many embeds, the null-safe walk of attribute chains, `array_merge()` of
  block tables per `parent()` of a trait block, `~` chains nested to the right.

## Runtime (`src/runtime`)

- `Template`: per-instance state of a compiled class: `program`, `family` (root program of the file), `key` (class
  key), `env_id`, `$this->macros` (`set_macro`), `$this->parent` (unresolved / none / resolved), `$this->traits`,
  `$this->traitAliases`, `$this->blocks` (own units and trait `BlockRef`s; `block_table()` builds the `Blocks` with
  `Arc<Self>`). `Blocks`: `$blocks` arrays (`merge` = `array_merge`); `BlockRef {template, unit}`.
  `TemplateObject`: the handle values on the operand stack.
- Compiled sources (`Template::source()`, `ModuleNode::compileGetSourceContext()`): what a template reports at
  runtime (its `getSourceContext()`, the source of its runtime errors and of the source policy check). With `debug` it
  is the loader's source. Without, `compile_source()` gives the program and its embedded programs a source without
  code, with the name and, for a template with a path, a path resolved when it is first needed (P24;
  `Source::with_lazy_path()`, Twig's `createWithLazyPath()`): `TemplatePath` ports `Template::getSourcePath()`, asking
  the loader of the program's first instance (taken in `Environment::construct()`, Twig's `$this->loader`) or, while
  the program has none, the loader it was compiled with, and giving `''` when that loader throws. The path is kept
  per program, where Twig keeps it per instance (`reference/deviations.md`, "Lazily resolved template paths").
- Error excerpts: `strip_code()` (the body of `without_code()`) keeps the file's code with the sources it strips
  (`Source::with_retained_code()`, one `Arc<[u8]>` per file shared by its embedded programs), invisible to
  `Source::code()`; `Error::source_excerpt()` and the report of `{:#}`/`{:?}` read it through
  `Source::excerpt_code()`, so excerpts work without `debug`.
- Template cache and `auto_reload` (Twig's `loadTemplate()` with `isAutoReload()`/`isTemplateFresh()`): `programs`
  maps a class to `Compiled { family, compiled_at, by_name }` (`compiled_at`: Unix seconds taken before the loader is
  asked for the source, standing for the cache file's timestamp; `by_name`: false for `createTemplate()` classes,
  whose code is in their key). `auto_reload` is an `AtomicBool` read once per load; off, loading is unchanged. On:
  `load_template_index()` calls `refresh()` (extensions' last modification and `Loader::is_fresh()` against
  `compiled_at`; a stale file is read again and compiled again unless its code equals the compiled code, which only
  moves `compiled_at`), and `load_class()` uses a cached instance only if `is_current()`: its family is the
  class's compiled file and every template it holds (`Template::held_templates()`: the trait templates its
  constructor loaded, its resolved parent) still has the class its name gives, refreshed, and is current itself
  (recursively, with a visited set). A stale instance is constructed again and replaces the cached one; replaced
  instances go to `retired` until the next recompilation, because macro namespaces hold their template weakly and a
  render may still use them. `load_own()` (embedded templates and a template using itself as a trait) constructs
  from the caller's own file, uncached, when that file was replaced meanwhile.
- `composition`: `yield_template` (`Template::yield()`), `get_parent`, `yield_block` (with `$templateContext`),
  `yield_parent_block`, `render_block`, `render_parent_block`, `has_block`, `block_names`, `load`
  (`Template::load()`: `string|TemplateWrapper|array` coercion, own class family, error source/line rules),
  `env_load`, `resolve_template`, `merge_include_variables`. Exception handlers sit exactly where Twig's are
  (`yield()`, `yieldBlock()` (block owner), `getParent()`); macros, arrows and captures have none.
- `macros`: the namespace objects (one per template, `getMacroNamespace()`; weak references to their template, so
  imports never form cycles), `call`/`has` (`MacroNamespace`), `TwigMacro::callLegacy()` checks and deprecations,
  PHP's binding of spread arguments to the macro closure (positional, named, reserved-name renaming, bucket); the
  public `MacroNamespace` handle (`TemplateWrapper::macro_namespace()`) and `TwigMacro` (a macro of a Rust closure)
  share that code.
- `attribute`: `get_attribute()` (`CoreExtension::getAttribute()`). A method call, `$object->$method(...$arguments)`
  in Twig, sends arguments with a named key the way `ZEND_SEND_UNPACK` does (P33): `ObjectRef::method_params()` finds
  the parameters of the method (those of the `__call()` trampoline for a missing or non-public method of a class
  with `__call()`), and `MethodParams::unpack()` checks each name as it is sent, so an unknown name fails at its
  element. Positional arguments, and objects that report no parameters, go through `CallArgs::from_spread()`.
  Classes report parameters with `Object::method_params()`: in src/value the objects of `ObjectBuilder`,
  `ArrayObject`, `ArrayIterator` and enum cases; in src/date the date classes, from the per-class tables of
  `args::method_params()` that their methods also bind with (P34); here `Markup`, `Twig\Source` and
  `Twig\TemplateWrapper`.
- `block_chain`: `BlockChain` (Twig 3.31), over `get_parent`, `Template::block_table()` and `yield_block`/`render_block`
  with the composed `Blocks`.
- `core_extension`: `CoreExtension::get_attribute()` (`attribute::get_attribute_in`) and the static helpers, which run
  the core runtimes through `call_callable` with functions of a private extension set named after them and an empty
  host program.
- `runtime_loader`: `RuntimeLoader` (Twig's `RuntimeLoaderInterface`) and `FactoryRuntimeLoader`.
- `sandbox`: `SecurityPolicyInterface` (trait for custom policies), `SecurityPolicy` (allow-lists, strict mode),
  `SourcePolicyInterface` (deprecated), `SecurityChecker`, `SecurityError`/`SecurityErrorKind`,
  `SandboxExtension` (Twig's class name: registers the `sandbox` tag and the sandbox visitor, holds the checker),
  `Sandbox` (Twig 3.29 facade), `SandboxBridgeRuntime`, `ensure_security_checked` (compiled `checkSecurity()`),
  `ensure_traits_allowed` (whose other failures the template handles: the line of the last marker, non-Twig
  exceptions wrapped). A violation is an `Error` of its own class (`ErrorKind::SecurityNotAllowedFilter`, ...);
  `SecurityError::of(&error)` gives the violation and its names back. `SecurityChecker::new()` and its public checks
  serve host code.
- `functions` (registered after the group modules in `extension/runtime/mod.rs`): `include`, `include_only`,
  `source`, `render_sandboxed`.
- `Environment` additions: `resolve_template`, `sandbox_checker`, `is_sandboxed`, `add_runtime`/`add_runtime_loader`/
  `runtime` (runtime objects by class, Twig's `getRuntime()`: the object registered for the class or created before,
  else the first one a runtime loader creates, kept from then on, else the escaper runtime for
  `Twig\Runtime\EscaperRuntime` (the default runtime loader), else the registered extension of that class name, kept
  as the runtime of the class from then on (P26; the value holds the `Arc<dyn Extension>`), else `Unable to load the
  "%s" runtime.`), `escaper_runtime` (`try_escaper_runtime` for the compiled constructor, which reports a failing
  runtime loader), `core_settings`, `load_family`, `load_template_index`, `reset_globals`, `is_template_fresh` (the
  executable's modification time stands for the extensions'); `load()` and the render methods take names or wrappers
  (`TemplateRef`).
- Per-render globals (`TemplateWrapper::with_globals()`): the wrapper carries an optional `Array`; its renders start
  with `VmState::with_globals()`, and every place Twig adds the globals to a context (`composition::yield_template`,
  `macros::run_macro`, the `with` tag in `interp`, the block methods of the wrapper and of its template object) asks
  `VmState::globals()`: the environment's globals, or with an overlay the environment's globals with the overlay's
  entries `insert`ed (as `add_global()` would set them), cached in the state and computed again only when the
  environment's globals array changes (`Array::ptr_eq`: `add_global()`/`reset_globals()` during the render). Template
  wrappers called from a template share the running state (and its overlay); renders started from Rust (callables,
  `MacroNamespace::call()`, `BlockChain`, the `CoreExtension` helpers) make their own state without one.
- `TemplateWrapper` as a value: `to_value()` / `from_value()` (`Twig\TemplateWrapper` object with `render`,
  `renderBlock`, `hasBlock`, `getBlockNames`, `getTemplateName`, `getDefaultEscapeStrategy`, `getSourceContext` (a
  `Twig\Source` object: code only when compiled with `debug`); ownership checked against the running
  environment).
- `Twig\Source` objects (`SourceObject`, P38): the three typed private properties of TWIG/src/Source.php in a
  `PropertyStore`, so dumps and casts see them as PHP does, and `__construct()`, `createWithLazyPath()`, `getCode()`,
  `getName()`, `getPath()`, `getColumn()` and `__serialize()`, bound and received like userland methods. The lazily
  resolved path of a template compiled without `debug` is a `SourcePathClosure`, the first-class callable
  `$this->getSourcePath(...)`, so the `Source` objects of one template instance compare equal
  (`zend_closure_compare()`) until `getPath()` (also called by `__serialize()`) replaces the closure with the path.
- `typed_property`: `verify_property_type()`, the port of `zend_verify_property_type()` in coercive typing mode, for
  the typed properties of the Twig classes implemented as host objects, which the value model leaves to each class
  (P39): `Markup::__construct()` assigns `?string $charset` through it (scalars are coerced, an array is a
  `TypeError`), and `Source::getPath()` the resolved `string|\Closure $path`.

## Callable runtimes (`src/extension/runtime`)

- `CallableRuntime` in the runtime slot of a `PhpCallable`, `Call<'_>` (arguments, injected values,
  `has_unpacked_arguments()` for calls with `...`), `install_runtimes`, the group modules (`strings`, `arrays`,
  `misc`) and `crate::runtime::functions` (`include`, `include_only`, `source`, `render_sandboxed`); each PHP callable
  has exactly one runtime entry.
- Shared state: the strings group's mbstring encodings (`strings::mb`, also used by the arrays group), the per-thread
  MT19937 of `random` and `shuffle` (`arrays::random`, seeded by the public `mt_srand()`).
- `callables` (P15): PHP callables as Twig's methods use them, in the class scope of `CoreExtension`:
  `check_callable()` checks a `callable` parameter (`zend_is_callable_ex()`: `uasort()` for `sort`, `array_filter()`
  and `CallbackFilterIterator` for `filter`), and `invoke()` calls a value (`ZEND_INIT_DYNAMIC_CALL`: `map`, `reduce`,
  `find`, the `has some` and `has every` operators, `Call::invoke()`). Closures, invokable objects,
  `[$object, 'method']`, `'Class::method'` and `['Class', 'method']` resolve like PHP (class lookup, `self`, `parent`
  and `static`, visibility, deprecations); a function name is never found, and a static method PHP would run fails
  with a `LogicException` when it is called (`reference/deviations.md`, "String callables").
- `misc/twig_classes.rs` (P27, generated by `twig_classes.gen.php` from the oracle's reflection): every class,
  interface, trait and enum of Twig 3.31.1 and the PHP classes they extend that src/value lacks (`Exception`,
  `Throwable`, `IteratorIterator`, `OuterIterator`), with their constants, enum cases and methods.
  `misc::constants::builtin_classes()` builds a class table from it (with `RoundingMode`); `find_class()` looks a name
  up in the environment's registry, then in that table, for `constant()`, the `constant` test, `enum()`,
  `enum_cases()` and the class lookups of callables.
- `EscaperRuntime` (custom escapers, safe classes) is the environment's `escaper_runtime()` (Twig's
  `getRuntime(EscaperRuntime::class)`, charset fixed at first use); `CoreSettings` (date formats, timezone, number
  format) is held by `CoreExtension` and reached with `Environment::core_settings()`.

## Integration hooks (done)

- Error model: `ErrorKind` has the sandbox classes (`Security`, `SecurityNotAllowed{Tag,Filter,Function,Test,Method,
  Property}`, built by `SecurityError::into_error()`; `SecurityError::of()` reads the names back) and
  `ErrorKind::Php` for PHP throwables that are not Twig errors (`Error::php(PhpError)`, `Error::class_name()`):
  `vm::Exception::from(Error)` turns them back into PHP throwables, so templates wrap them (`An exception has been
  thrown during the rendering of a template ("...")`) and `compile_source()` wraps them while compiling. The
  `FilesystemLoader` reports PHP warnings as `ErrorException`s and `realpath()`'s `ValueError` this way.
- Visitors: `EscaperExtension::node_visitors()` and `SandboxExtension::node_visitors()` return their visitor;
  `NodeVisitor::class_name()` names them; `ExtensionSet::retain_node_visitors()` drops visitors after initialization
  (the parser tests keep the parser's own, like the oracle's `keep_parser_visitors()`).
- One `SandboxExtension` type (`runtime::sandbox`, re-exported by `twig::extension`, `Default` = a policy allowing
  nothing, not sandboxed globally).
- Codegen: `CompileOptions { debug, enums }`: `EnumFunction`/`EnumCasesFunction` check literal names at compile time
  (`enum_exists()` through the environment's classes) and inline the case(s) as constants; `Program::is_debug()`
  gives the code of `TemplateWrapper::getSourceContext()` (a `Twig\Source` object in templates).
- The `constant` test uses PHP's `constant()` over the shipped PHP constant table (`misc::constants`).
- Sandbox coercion: `CallableParameter::string_coercion_safe()` for host callables,
  `CustomExpr`/`CustomNode::string_coerced_child_names()` for node classes of extensions.
- Node classes of extensions (`ast::CustomNode`, `ast::CustomExpr`, made with `Node::custom`/`Expr::custom`):
  `compile()` writes the node's code into the unit being compiled through `lltl::Compiler` (Twig's `Compiler`):
  `add_debug_info`, `subcompile`/`subcompile_expr`, constants, locals (`getVarName()`), `$context` reads and writes,
  output and captures, PHP operators, forward `Jump`s and backward `Mark`s, `call` (`compileCallable()`, bound at
  compile time) and `call_runtime` (a `NodeRuntime` closure getting a `NodeCall`: the arguments, `$context`, the
  output, the environment, `invoke`). The builder verifies the stack discipline as the code is written (values
  taken only from what the node pushed in its region, statements stack-neutral, expressions one value, jumps landing
  at the height they left, no jump into or out of a capture or an argument list, handles of one builder only) and
  reports violations as `LogicException`s of the compilation. Without `compile()`, Twig's `Node::compile()`: statement
  children in order, the only child of an expression. The codegen buffers its deprecations (reported in order when
  it ends) so that the builder can borrow it. Classification: `callable()` makes a class a `FilterExpression`,
  `FunctionExpression` or `TestExpression` subclass for the safe analysis, the escaper's `pre_escape`, the sandbox
  (collection, `wrapNode()`, `CallableParameters`, the inherited `getStringCoercedChildNames()`) and the optimizer's
  `include()`; `operand_names_to_escape()` an `OperatorEscapeInterface` (`escapeConditional()`, the intersected
  safety, the sandbox's operand search). `safe_analysis::check_analysis()` raises the `LogicException`s Twig's
  analysis traversal throws for such classes (more than two operands, missing children) when the escaper pass has
  met one. `php::generated_parse_error()` lets the direct children of such classes be spreads (they write no PHP).

## Remaining work

1. Compiled-template caching across processes (optional, roadmap phase 6).
2. Public API review and publishing (roadmap phase 6).
3. Defects found by research/pure-rust.md (§5), not fixed yet:
   - three stores that grow without bound in a long-running host: `FilesystemLoader`'s error cache (20 MB after
     100,000 distinct missing names; a template with data-dependent includes can drive it), compiled string templates
     (62 MB after 20,000 distinct `render_string` sources; `template_from_string` reaches it from a template), and the
     notice list under the `Collect` and `Error` policies;
   - `constant()` strips a leading backslash twice (`misc/constants.rs` and `runtime/constants.rs`), so a name with
     two of them (`\\DATE_ATOM`) is found where PHP finds none.

Not planned: tables for multi-byte and table-based encodings in the mbstring functions (`upper`, `length`, `slice`,
...) and further clean-room iconv charsets: no measured use (research/pure-rust.md §3.4). Under a single-byte legacy
charset (`true-twig`) only the four case filters throw today; under a multi-byte one `length`, `slice`, `first`,
`last` and `split`
do too.

## Tests

- `tests/engine.rs` + `tests/engine/` run the oracle batches of `tests/vectors/engine/` (generator:
  `tests/vectors/engine/engine.gen.py`, which reproduces every committed batch byte for byte): stage 1's topics and
  `inheritance` (140), `traits` (58), `embed` (57), `include` (119), `macros` (119), `composition_errors` (60),
  `sandbox` (131), `api` (14 scripts of API calls: `TemplateWrapper` block methods, `resolveTemplate()`, `Sandbox`,
  `render_sandboxed()`). Composition topics run each case in its own PHP process with a filesystem cache, load only
  the main template first (`load_all: false`), and set strict policies and allowed tests after loading, as their
  `data_php` does.
- `tests/dev_loop.rs`: error reports and `Error::source_excerpt()` (with and without `debug`, line breaks, long lines,
  previous errors), `auto_reload` on templates written to a temporary directory (edits of the page, its layout, an
  include, a `use`d template, an embedded template's parent and imported macros; syntax errors until fixed; files
  rewritten unchanged; held wrappers; off and switched at runtime; `ArrayLoader` changes; threads), `Array::extend`.
- `tests/engine_api.rs`: environment lifecycle, cache, string templates, sinks, diagnostics policies, host callables,
  depth limits, threads, the block API, wrappers as values, template recursion limits and native stack use, sandbox
  toggles across errors and threads, custom and source policies, and the integration hooks (oracle-verified):
  PHP throwables of loaders wrapped by templates, sandbox error kinds, the escaper runtime, the `CoreExtension`
  settings, `getSourceContext()`, `mt_srand()`, compile-time enum checks, runtimes falling back to extensions (P26),
  lazily resolved source paths and the `Twig\Source` methods (P24, P38).
- `tests/engine_parity.rs`, `tests/runtime_parity.rs` and `tests/callables_parity.rs` replay the oracle vectors of
  phase 5's parity fixes with `tests/replay` (`tests/vectors/engine/parity/`, inline, and
  `tests/vectors/callables/parity/`): constant folding and the line rules above (P31, P35–P37), runtime fixes,
  callables and the class table (P15, P27). The fuzz regression vectors (`tests/fuzz_regressions.rs`,
  `tests/vectors/fuzz/`) cover the rest, the method parameters of P33 and P34 among them.
- `tests/fixtures.rs`: Twig's integration fixtures through the `Environment` (ratchet `tests/twig/known-failures.txt`).
- `tests/custom_nodes.rs`: node classes of extensions (tags compiling themselves, expression classes of callables and
  operators) against the oracle vectors `tests/vectors/custom_nodes.json`, whose generator
  `tests/vectors/custom_nodes.gen.php` holds the PHP counterparts of the Rust classes; the builder's checks; runtimes.
