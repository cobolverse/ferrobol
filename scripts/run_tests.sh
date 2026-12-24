#!/usr/bin/env bash
# Regression runner: compile every *.cbl through both backends and diff
# the output against the saved references (*_vm.txt / *_nat2.txt).
# Missing references are created from the current output.
# A NAME.rc file holds the exit status NAME.cbl must end with (RETURN-CODE)
# on both backends; without one the status isn't checked.
# A NAME.vmonly file marks a program the native backend can't build yet:
# native must refuse it with a build error, and only the VM output is diffed.
set -u
cd "$(dirname "$0")/.."
# ferrobol.exe on Windows; on Linux the native backend writes ELF programs
BIN=target/release/ferrobol.exe
[ -f "$BIN" ] || [ "$(uname -s)" != "Linux" ] || BIN=target/release/ferrobol
if [ ! -f "$BIN" ]; then
  cargo build --release || exit 1
fi
TMP=target/testrun
mkdir -p "$TMP"
pass=0; fail=0; new=0
for f in *.cbl; do
  name="${f%.cbl}"
  # ---- VM backend ----
  "./$BIN" "$f" > "$TMP/${name}_vm.out" 2>&1
  vm_rc=$?
  if [ -f "${name}.rc" ] && [ "$vm_rc" -ne "$(cat "${name}.rc")" ]; then
    echo "FAIL(vm exit): $name exited $vm_rc, expected $(cat "${name}.rc")"
    fail=$((fail+1))
  fi
  if [ -f "${name}_vm.txt" ]; then
    if diff -q "$TMP/${name}_vm.out" "${name}_vm.txt" > /dev/null; then
      pass=$((pass+1))
    else
      echo "FAIL(vm): $name"; diff "${name}_vm.txt" "$TMP/${name}_vm.out" | head -6
      fail=$((fail+1))
    fi
  else
    cp "$TMP/${name}_vm.out" "${name}_vm.txt"
    echo "new reference saved: ${name}_vm.txt"
    new=$((new+1))
  fi
  # ---- native backend ----
  "./$BIN" "$f" --native > "$TMP/${name}_nat.out" 2>&1
  nat_rc=$?
  if [ -f "${name}.vmonly" ]; then
    if [ "$nat_rc" -ne 0 ] && grep -q "^native build error:" "$TMP/${name}_nat.out"; then
      pass=$((pass+1))
    else
      echo "FAIL(native): $name is VM-only but native didn't refuse it (exit $nat_rc)"
      fail=$((fail+1))
    fi
    continue
  fi
  if [ -f "${name}.rc" ] && [ "$nat_rc" -ne "$(cat "${name}.rc")" ]; then
    echo "FAIL(native exit): $name exited $nat_rc, expected $(cat "${name}.rc")"
    fail=$((fail+1))
  fi
  grep -v "^native:" "$TMP/${name}_nat.out" > "$TMP/${name}_nat.clean"
  ref="${name}_nat2.txt"
  [ -f "$ref" ] || ref="${name}_nat.txt"
  if [ -f "$ref" ]; then
    if diff -q "$TMP/${name}_nat.clean" "$ref" > /dev/null; then
      pass=$((pass+1))
    else
      echo "FAIL(native): $name"; diff "$ref" "$TMP/${name}_nat.clean" | head -6
      fail=$((fail+1))
    fi
  else
    cp "$TMP/${name}_nat.clean" "${name}_nat2.txt"
    echo "new reference saved: ${name}_nat2.txt"
    new=$((new+1))
  fi
done

# ---- negative tests: every neg/*.cbl must exit non-zero on BOTH backends ----
neg_pass=0; neg_fail=0
for f in neg/*.cbl; do
  "./$BIN" "$f" > /dev/null 2>&1; vm_rc=$?
  "./$BIN" "$f" --native > /dev/null 2>&1; nat_rc=$?
  if [ "$vm_rc" -ne 0 ] && [ "$nat_rc" -ne 0 ]; then
    neg_pass=$((neg_pass+1))
  else
    echo "FAIL(neg): $f (vm=$vm_rc nat=$nat_rc)"
    neg_fail=$((neg_fail+1))
  fi
done

echo "----"
echo "pass=$pass fail=$fail neg_ok=$neg_pass neg_fail=$neg_fail new_references=$new"
[ "$fail" -eq 0 ] && [ "$neg_fail" -eq 0 ]