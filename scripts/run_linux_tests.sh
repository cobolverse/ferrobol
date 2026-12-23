#!/usr/bin/env bash
# The VM half of run_tests.sh, on Linux, plus the programs in linux/ that
# only Linux can run (CALLs of C library functions). Every *.cbl with a
# *_vm.txt reference must print exactly that; every neg/*.cbl must exit
# non-zero. Without the bytecode optimizer (-O0) each program must print the
# same; only the "compiled ..." line, which counts instructions, may differ.
set -u
cd "$(dirname "$0")/.."
BIN=target/release/ferrobol
if [ ! -x "$BIN" ]; then
  cargo build --release || exit 1
fi
pass=0; fail=0
for f in *.cbl linux/*.cbl; do
  name="${f%.cbl}"
  out=$(timeout 60 "./$BIN" "$f" 2>&1); rc=$?
  if [ -f "${name}.rc" ] && [ "$rc" -ne "$(cat "${name}.rc")" ]; then
    echo "FAIL(vm exit): $name exited $rc, expected $(cat "${name}.rc")"
    fail=$((fail+1))
  fi
  if [ -f "${name}_vm.txt" ]; then
    if [ "$out" == "$(cat "${name}_vm.txt")" ]; then
      pass=$((pass+1))
    else
      echo "FAIL(vm): $name"; diff "${name}_vm.txt" <(echo "$out") | head -6
      fail=$((fail+1))
    fi
  fi
  o1=$(grep -v "^compiled " <<< "$out")
  o0=$(timeout 60 "./$BIN" -O0 "$f" 2>&1); rc0=$?
  if [ "$rc0" -eq "$rc" ] && [ "$(grep -v "^compiled " <<< "$o0")" == "$o1" ]; then
    pass=$((pass+1))
  else
    echo "FAIL(-O0): $name"; diff <(echo "$o1") <(echo "$o0") | head -6
    fail=$((fail+1))
  fi
done
for f in neg/*.cbl; do
  if timeout 60 "./$BIN" "$f" > /dev/null 2>&1; then
    echo "FAIL(neg): $f was accepted"; fail=$((fail+1))
  else
    pass=$((pass+1))
  fi
done
echo "----"
echo "pass=$pass fail=$fail"
[ "$fail" -eq 0 ]
