Deep nesting on wasm32 (`research/stack.md`, "Where the stack cannot grow"): `cargo build [--release] --target
wasm32-wasip1` here, then

- `node run.mjs target/wasm32-wasip1/release/wasm-probe.wasm <kind> <levels>` runs one case (without a kind it lists
  them; Node's stack: `--stack-size=<KiB>`): exit 0 and 3 are answers of the engine, `TRAP` is Node stopping the program;
- `node --liftoff-only sweep.mjs <file.wasm> <out.json> <plain|every> <kind,kind,...>` finds the deepest level that works and
  the smallest stack that is always enough (`P` workers, `SECONDS` a case may take, `DEEP` more depths to try). A debug
  build is best swept in several calls: Node.js 24 sometimes crashes when many workers end.
