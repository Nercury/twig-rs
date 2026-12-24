import { WASI } from 'node:wasi'; import { readFileSync } from 'node:fs';
const [,, file, ...args] = process.argv;
const wasi = new WASI({ version: 'preview1', args: ['p', ...args], env: {} });
const m = await WebAssembly.compile(readFileSync(file));
const i = await WebAssembly.instantiate(m, wasi.getImportObject());
const t = performance.now();
try { console.log('exit', wasi.start(i)); } catch (e) { console.log('TRAP ' + e.message); if (process.env.S) console.log(e.stack); }
if (process.env.T) console.log((performance.now() - t).toFixed(0), 'ms', (i.exports.memory.buffer.byteLength / 1048576).toFixed(0), 'MiB');
