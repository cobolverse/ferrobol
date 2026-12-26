// Runs a .wasm program made by `ferrobol prog.cbl --wasm` in a browser (or
// in Node, or anywhere else with WebAssembly). No dependencies.
//
//   import { runCobol } from './cobol-wasm.js';
//   const { exitCode, stdout } = await runCobol(fetch('prog.wasm'));
//
// The module is a WASI preview 1 command, so wasmtime and other WASI
// runtimes run it without this file; this is the small part of WASI such
// programs use, with files kept in memory.

class Exit {
  constructor(code) { this.code = code; }
}

/**
 * Run a program to its end.
 *
 * @param source  the module: bytes, a WebAssembly.Module, a Response, or a promise of one
 * @param options
 *   stdout(text, bytes), stderr(text, bytes): called with output as it is
 *     written; its text is also returned
 *   files: a Map of name -> Uint8Array the program can OPEN; files it
 *     writes are put here
 *   functions: what `CALL "name"` calls when no program unit has that name:
 *     { name: (...args) => int }. Arguments and results are 32-bit integers;
 *     BY REFERENCE passes an address in `this.memory` (a DataView is at
 *     `this.view()`, and `this.text(address, length)` reads text). When
 *     RETURNING an 8-byte item the result must be a BigInt.
 * @returns {Promise<{exitCode: number, stdout: string, stderr: string, files: Map}>}
 */
export async function runCobol(source, { stdout, stderr, files = new Map(), functions = {} } = {}) {
  source = await source;
  if (typeof Response !== 'undefined' && source instanceof Response) source = await source.arrayBuffer();
  const module = source instanceof WebAssembly.Module ? source : await WebAssembly.compile(source);

  let memory;
  const view = () => new DataView(memory.buffer);
  const bytes = (at, n) => new Uint8Array(memory.buffer, at, n);
  const sinks = { 1: { text: '', on: stdout }, 2: { text: '', on: stderr } };
  // a multi-byte character may be split between two writes
  for (const s of Object.values(sinks)) s.decoder = new TextDecoder();
  const open = new Map(); // descriptor -> { name, at, write }
  let nextFd = 4; // 3 is the directory

  const BADF = 8, NOENT = 44;
  const wasi = {
    fd_write(fd, iovs, count, written) {
      const v = view();
      let total = 0;
      for (let i = 0; i < count; i++) {
        const at = v.getUint32(iovs + 8 * i, true), n = v.getUint32(iovs + 8 * i + 4, true);
        const f = open.get(fd), sink = sinks[fd];
        if (sink) {
          const t = sink.decoder.decode(bytes(at, n), { stream: true });
          sink.text += t;
          sink.on?.(t, bytes(at, n));
        } else if (f?.write) {
          const old = files.get(f.name), grown = new Uint8Array(old.length + n);
          grown.set(old);
          grown.set(bytes(at, n), old.length);
          files.set(f.name, grown);
        } else {
          return BADF;
        }
        total += n;
      }
      v.setUint32(written, total, true);
      return 0;
    },
    fd_read(fd, iovs, count, read) {
      const v = view(), f = open.get(fd);
      if (!f || f.write) return BADF;
      let total = 0;
      for (let i = 0; i < count; i++) {
        const at = v.getUint32(iovs + 8 * i, true), n = v.getUint32(iovs + 8 * i + 4, true);
        const part = files.get(f.name).subarray(f.at, f.at + n);
        bytes(at, n).set(part);
        f.at += part.length;
        total += part.length;
      }
      v.setUint32(read, total, true);
      return 0;
    },
    fd_close(fd) {
      return open.delete(fd) ? 0 : BADF;
    },
    path_open(dir, look, path, length, how, rights, inherited, flags, result) {
      const name = new TextDecoder().decode(bytes(path, length));
      const write = (rights & 64n) !== 0n;
      // create (and, unless appending, truncate)
      if (how & 1) {
        if (!(flags & 1) || !files.has(name)) files.set(name, new Uint8Array());
      } else if (!files.has(name)) {
        return NOENT;
      }
      open.set(nextFd, { name, at: 0, write });
      view().setUint32(result, nextFd++, true);
      return 0;
    },
    proc_exit(code) {
      throw new Exit(code);
    },
  };

  const host = {
    get memory() { return memory; },
    view,
    text: (at, n) => new TextDecoder().decode(bytes(at, n)),
  };
  const env = {};
  for (const { module: from, name } of WebAssembly.Module.imports(module)) {
    if (from !== 'env') continue;
    const f = functions[name];
    if (!f) throw new Error(`CALL "${name}": no such program in the source, and no function of that name was supplied`);
    env[name] = f.bind(host);
  }

  const { exports } = await WebAssembly.instantiate(module, { wasi_snapshot_preview1: wasi, env });
  memory = exports.memory;
  let exitCode = 0;
  try {
    exports._start();
  } catch (e) {
    if (!(e instanceof Exit)) throw e;
    exitCode = e.code;
  }
  return { exitCode, stdout: sinks[1].text, stderr: sinks[2].text, files };
}
