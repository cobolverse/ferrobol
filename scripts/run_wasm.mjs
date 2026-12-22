// Run a compiled program with docs/cobol-wasm.js, the browser host:
//   node scripts/run_wasm.mjs prog.wasm
// Files the program may OPEN are the ones in the current directory; files
// it writes are written there. --wasi runs it on Node's own WASI instead,
// which checks that the module is a proper WASI command.
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { runCobol } from '../docs/cobol-wasm.js';

const wasi = process.argv.includes('--wasi');
const path = process.argv.slice(2).find(a => !a.startsWith('--'));
const module = readFileSync(path);

if (wasi) {
  process.removeAllListeners('warning');
  process.on('warning', () => {});
  const { WASI } = await import('node:wasi');
  const w = new WASI({ version: 'preview1', preopens: { '.': '.' }, returnOnExit: true });
  const { instance } = await WebAssembly.instantiate(module, w.getImportObject());
  process.exitCode = w.start(instance);
} else {
  // the current directory, read when a name is first asked for
  const files = new class extends Map {
    has(name) {
      if (!super.has(name) && existsSync(name)) super.set(name, new Uint8Array(readFileSync(name)));
      return super.has(name);
    }
    set(name, data) {
      this.changed = (this.changed ?? new Set()).add(name);
      return super.set(name, data);
    }
  };
  const r = await runCobol(module, {
    files,
    stdout: (_, bytes) => writeFileSync(1, bytes),
    stderr: (_, bytes) => writeFileSync(2, bytes),
  });
  for (const name of files.changed ?? []) writeFileSync(name, files.get(name));
  process.exitCode = r.exitCode;
}
