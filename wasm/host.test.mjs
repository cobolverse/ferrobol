// What only the browser host (docs/cobol-wasm.js) can show: functions the
// page supplies, files in memory, and the size and shape of a module.
//   node --test wasm/host.test.mjs        (after cargo build --release)
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, copyFileSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { runCobol } from '../docs/cobol-wasm.js';

const root = fileURLToPath(new URL('..', import.meta.url));
const exe = ['ferrobol', 'ferrobol.exe'].map(n => join(root, 'target/release', n)).find(existsSync);
const dir = mkdtempSync(join(tmpdir(), 'ferrobol-'));

function compile(source) {
  const copy = join(dir, 'prog.cbl');
  copyFileSync(join(root, source), copy);
  execFileSync(exe, [copy, '--wasm'], { stdio: 'pipe' });
  return readFileSync(join(dir, 'prog.wasm'));
}

test('hello world is small and imports one function', async () => {
  const wasm = compile('wasm/hello.cbl');
  assert.ok(wasm.length < 350, `${wasm.length} bytes`);
  const module = new WebAssembly.Module(wasm);
  assert.deepEqual(WebAssembly.Module.imports(module).map(i => i.name), ['fd_write']);
  const seen = [];
  const r = await runCobol(module, { stdout: t => seen.push(t) });
  assert.equal(r.stdout, 'Hello from COBOL\n');
  assert.deepEqual(seen, ['Hello from COBOL\n']);
  assert.equal(r.exitCode, 0);
});

// no reference files: the native back end can't build deepcall.cbl, and
// GnuCOBOL goes on differently after the GO TOs in gotoout.cbl
for (const name of ['deepcall', 'gotoout']) {
  test(`${name}.cbl does what it does on the VM`, async () => {
    const vm = spawnSync(exe, [join(root, 'wasm', `${name}.cbl`)], { encoding: 'utf8' });
    const r = await runCobol(compile(`wasm/${name}.cbl`));
    assert.equal(r.stdout, vm.stdout);
    assert.equal(r.stderr, vm.stderr.replace(/^compiled .*\n/, ''));
    assert.equal(r.exitCode, vm.status);
  });
}

test('CALL reaches functions the page supplies', async () => {
  let output = '';
  const r = await runCobol(compile('wasm/jscall.cbl'), {
    stdout: t => { output += t; },
    functions: {
      multiply(a, b) {
        assert.equal(output, 'BEFORE\n', 'output comes before the call');
        return a * b;
      },
      setTitle(at, length) {
        assert.equal(this.text(at, length), 'COBOL ON WEB');
        new Uint8Array(this.memory.buffer, at, 5).set(new TextEncoder().encode('RUNNY'));
        return 0;
      },
      whole: n => n,
      bigNumber: () => 123456789012n,
    },
  });
  assert.equal(r.stdout, 'BEFORE\nAREA -000001280\nTITLE RUNNY ON WEB\nWHOLE +000000012\nBIG 123456789012\n');
  assert.equal(r.exitCode, 3);
});

test('a CALL nobody answers is refused by name', async () => {
  await assert.rejects(runCobol(compile('wasm/jscall.cbl')), /CALL "multiply"/);
});

test('files stay in memory', async () => {
  const r = await runCobol(compile('filedemo.cbl'));
  const reference = readFileSync(join(root, 'filedemo_vm.txt'), 'utf8');
  assert.equal(r.stdout, reference.slice(reference.indexOf('\n') + 1));
  assert.ok(r.files.size > 0);
});

test('a run-time error goes to stderr, after the output', async () => {
  const r = await runCobol(compile('errline.cbl'));
  assert.match(r.stderr, /^runtime error: .* \(line \d+\)\n$/);
  assert.equal(r.exitCode, 1);
});
