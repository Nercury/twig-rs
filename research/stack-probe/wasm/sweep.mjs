// node --no-warnings [v8 flags] sweep.mjs <file.wasm> <out.json> <mode> [kinds]
// Runs each case in a Worker with a chosen stack; finds the deepest that works, then the smallest stack that never traps.
import { Worker, isMainThread, workerData, parentPort } from 'node:worker_threads';
import { WASI } from 'node:wasi';
import { readFileSync, writeFileSync, openSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
const self = fileURLToPath(import.meta.url);
if (!isMainThread) {
  const { module, args, out } = workerData;
  const wasi = new WASI({ version: 'preview1', args: ['p', ...args], env: {}, stdout: out, stderr: out, returnOnExit: true });
  const i = await WebAssembly.instantiate(module, wasi.getImportObject());
  let r;
  const t = performance.now();
  try { r = wasi.start(i) ?? 0; } catch (e) { r = 'TRAP ' + e.message; }
  parentPort.postMessage([r, performance.now() - t]);
} else {
  const [,, file, outFile, mode, only] = process.argv;
  const module = await WebAssembly.compile(readFileSync(file));
  const nul = openSync(process.platform === 'win32' ? 'NUL' : '/dev/null', 'w');
  const SECONDS = +(process.env.SECONDS ?? 10);
  const late = new Set();
  const run = (kib, args) => new Promise((resolve) => {
    // Node keeps 192 KiB of the thread's stack for itself
    const w = new Worker(self, { workerData: { module, args: args.map(String), out: nul }, resourceLimits: { stackSizeMb: (kib + 192) / 1024, maxOldGenerationSizeMb: 1024 } });
    let done = false;
    const end = (v) => { if (!done) { done = true; w.terminate(); resolve(v); } };
    // a case that takes too long says nothing about the stack
    const timer = setTimeout(() => { late.add(args[0]); end([-1, SECONDS * 1000]); }, SECONDS * 1000);
    w.on('message', (v) => { clearTimeout(timer); end(v); });
    w.on('error', (e) => { clearTimeout(timer); end(['ERROR ' + e.message, 0]); });
    w.on('exit', () => { clearTimeout(timer); end(['EXIT', 0]); });
  });
  const trap = (r) => typeof r === 'string';
  if (process.env.ONE) {
    const [kib, ...args] = process.env.ONE.split(' ');
    console.log(await run(+kib, args));
    process.exit(0);
  }
  const kinds = only.split(',');
  const R = (process.env.R ?? '0').split(',').map(Number);
  const deep = (process.env.DEEP ?? '1000,5000').split(',').map(Number);
  const results = [];
  const jobs = [];
  for (const kind of kinds) for (const r of R) jobs.push([kind, r]);
  async function one(kind, r) {
    // the deepest n that works
    let lo = 0, hi = 1, bad = null;
    const note = {};
    const probe = async (n) => { const [c, ms] = await run(4000, [kind, n, r, mode]); note[c] = (note[c] ?? 0) + 1; if (c !== 0 && c !== 3 && c !== -1) bad = [n, c]; note.ms = Math.max(note.ms ?? 0, ms); return c; };
    while (hi <= 8192 && await probe(hi) === 0) { lo = hi; hi *= 2; }
    let limit = lo;
    if (hi <= 8192) { let a = lo, b = hi; while (b - a > 1) { const m = (a + b) >> 1; if (await probe(m) === 0) a = m; else b = m; } limit = a; }
    const depths = [...new Set([limit, limit + 1, Math.ceil(limit * 1.1) + 1, Math.ceil(limit * 1.25) + 1, Math.ceil(limit * 1.5) + 1, limit * 2 + 1, ...deep])];
    let worst = [0, 0];
    for (const n of depths) {
      if ((await run(worst[0] || 100, [kind, n, r, mode])).every?.((v, i) => i || !trap(v))) continue;
      let a = worst[0] || 100, b = 984;
      while (b < 4000 && trap((await run(b, [kind, n, r, mode]))[0])) b += 500;
      while (b - a > 8) { const m = (a + b) >> 1; if (trap((await run(m, [kind, n, r, mode]))[0])) a = m; else b = m; }
      worst = [b, n];
    }
    return { kind, r, mode, limit, need: worst[0], at: worst[1], note, bad };
  }
  let next = 0;
  await Promise.all(Array.from({ length: +(process.env.P ?? 4) }, async () => {
    while (next < jobs.length) {
      const [kind, r] = jobs[next++];
      const x = await one(kind, r);
      results.push(x);
      if (process.env.V || x.need > 984 || x.bad) console.log(JSON.stringify(x));
    }
  }));
  results.sort((x, y) => y.need - x.need);
  writeFileSync(outFile, JSON.stringify(results, null, 0).replaceAll('},{', '},\n{'));
  if (late.size) console.log(`not finished within ${SECONDS} s at some depth: ${[...late].join(' ')}`);
  for (const x of results.slice(0, 15)) console.log(`${String(x.need).padStart(5)} KiB at n=${x.at} (works to ${x.limit}) ${x.kind} r=${x.r} ${x.mode}`);
  process.exit(0);
}
