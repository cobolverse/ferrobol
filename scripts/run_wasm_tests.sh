#!/usr/bin/env bash
# The WebAssembly back end against the VM: every *.cbl compiled with --wasm
# must print what the VM's reference (*_vm.txt) says and end with the same
# exit status, under the browser host (docs/cobol-wasm.js) and under Node's
# WASI. Every neg/*.cbl must fail to compile or fail when run. Needs Node.
set -u
cd "$(dirname "$0")/.."
BIN=target/release/ferrobol
[ -f "$BIN.exe" ] && BIN="$BIN.exe"
if [ ! -f "$BIN" ]; then
  cargo build --release || exit 1
fi
TMP=target/wasmtest
mkdir -p "$TMP"
pass=0; fail=0
for f in *.cbl; do
  name="${f%.cbl}"
  [ -f "${name}_vm.txt" ] || continue
  if ! "./$BIN" "$f" --wasm > "$TMP/compile" 2>&1; then
    echo "FAIL(wasm): $name doesn't compile: $(tail -1 "$TMP/compile")"
    fail=$((fail+1))
    continue
  fi
  want_rc=0
  [ -f "${name}.rc" ] && want_rc=$(cat "${name}.rc")
  grep -q "^runtime error:" "${name}_vm.txt" && want_rc=1
  for host in "" --wasi; do
    # like the reference: the "compiled" line, then the output
    { grep "^compiled" "$TMP/compile"; node scripts/run_wasm.mjs $host "$name.wasm" 2>&1; } > "$TMP/$name.out"
    node scripts/run_wasm.mjs $host "$name.wasm" > /dev/null 2>&1; rc=$?
    if ! diff -q "${name}_vm.txt" "$TMP/$name.out" > /dev/null; then
      echo "FAIL(wasm$host): $name"; diff "${name}_vm.txt" "$TMP/$name.out" | head -6
      fail=$((fail+1))
    elif [ "$rc" -ne "$want_rc" ]; then
      echo "FAIL(wasm$host exit): $name exited $rc, expected $want_rc"
      fail=$((fail+1))
    else
      pass=$((pass+1))
    fi
  done
  rm -f "$name.wasm"
done
for f in neg/*.cbl; do
  out="${f%.cbl}.wasm"
  if "./$BIN" "$f" --wasm > /dev/null 2>&1 && node scripts/run_wasm.mjs "$out" > /dev/null 2>&1; then
    echo "FAIL(neg): $f was accepted"; fail=$((fail+1))
  else
    pass=$((pass+1))
  fi
  rm -f "$out"
done
echo "----"
echo "wasm: pass=$pass fail=$fail"
[ "$fail" -eq 0 ]
