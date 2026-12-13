"""Smoke-test the browser wasm build with wasmtime: compile + run a
program entirely in wasm, verifying fb_compile / fb_run / output capture."""
import sys, wasmtime

SRC = b"""       IDENTIFICATION DIVISION.
       PROGRAM-ID. HELLO.
       PROCEDURE DIVISION.
           DISPLAY "HELLO FROM WASM".
           STOP RUN.
"""
SRC2 = b"""       IDENTIFICATION DIVISION.
       PROGRAM-ID. CT.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 A PIC S9(4) VALUE -5.
       01 C PIC S9(4).
       PROCEDURE DIVISION.
           CALL 'DOUBLE' USING BY REFERENCE A RETURNING C.
           DISPLAY C.
           STOP RUN.
       IDENTIFICATION DIVISION.
       PROGRAM-ID. DOUBLE.
       DATA DIVISION.
       LINKAGE SECTION.
       01 D-IN PIC S9(4).
       01 D-OUT PIC S9(4).
       PROCEDURE DIVISION.
           COMPUTE D-OUT = D-IN * 2.
           GOBACK.
"""
SRC3 = b"""       IDENTIFICATION DIVISION.
       PROGRAM-ID. BAD.
       PROCEDURE DIVISION.
           CALL 'NOPE' USING A.
           STOP RUN.
"""

def run_case(mod, src, expect_out=None, expect_err=None):
    store = wasmtime.Store(engine)
    inst = wasmtime.Instance(store, mod, [])
    ex = inst.exports(store)
    mem = ex["memory"]
    mem.grow(store, 8)  # scratch buffers; allocator grows further as needed
    mem.grow(store, 8)  # our scratch buffers; the allocator grows further as needed
    def put(off, data):
        mem.write(store, off, data)
    def rd(off, n):
        return bytes(mem.read(store, off, n))
    import struct
    put(0, src)                      # source at 0
    put(60000, b"\0" * 512)         # err buffer @60000, len @60512
    put(61000, b"\0" * 4096)        # out buffer @61000, len @61512? use 65000
    put(65000, b"\0" * 4)           # out_len
    rc = ex["fb_compile"](store, 0, len(src), 60000, 65004)
    elen = struct.unpack("<i", rd(65004 - 4, 4)[0:4])[0] if False else None
    # err_len written to 65004? No: fb_compile(src, len, err, err_len)
    # err_len ptr = 65004 collides with out_len; redo with distinct slots
    return rc

# simpler: single-purpose call with distinct pointers
def call(mod, fn, src, out_expect=None, err_expect=None):
    store = wasmtime.Store(engine)
    inst = wasmtime.Instance(store, mod, [])
    ex = inst.exports(store)
    mem = ex["memory"]
    mem.grow(store, 8)  # scratch buffers; allocator grows further as needed
    SRC_OFF, ERR_OFF, ERRL_OFF, OUT_OFF, OUTL_OFF = 1024, 32768, 36864, 4096, 53248
    mem.write(store, src, SRC_OFF)
    rc = ex["fb_compile"](store, SRC_OFF, len(src), ERR_OFF, ERRL_OFF)
    import struct
    elen = struct.unpack("<i", bytes(mem.read(store, ERRL_OFF, ERRL_OFF+4)))[0]
    err = bytes(mem.read(store, ERR_OFF, ERR_OFF+elen)).decode() if elen > 0 else ""
    if rc == 0:
        rc2 = ex["fb_run"](store, OUT_OFF, 20480, OUTL_OFF, ERR_OFF, ERRL_OFF)
        olen = struct.unpack("<i", bytes(mem.read(store, OUTL_OFF, OUTL_OFF+4)))[0]
        out = bytes(mem.read(store, OUT_OFF, OUT_OFF+olen)).decode()
        elen2 = struct.unpack("<i", bytes(mem.read(store, ERRL_OFF, ERRL_OFF+4)))[0]
        err2 = bytes(mem.read(store, ERR_OFF, ERR_OFF+elen2)).decode() if elen2 > 0 else ""
        return rc2, out, err2
    return rc, "", err

engine = wasmtime.Engine()
mod = wasmtime.Module.from_file(engine, sys.argv[1] if len(sys.argv) > 1
    else "ferrobol/target/wasm32-unknown-unknown/release/ferrobol.wasm")

fails = 0
rc, out, err = call(mod, "fb_compile", SRC)
print("case1:", rc, repr(out), repr(err))
if not (rc == 0 and out == "HELLO FROM WASM\n"): fails += 1
rc, out, err = call(mod, "fb_compile", SRC2)
print("case2:", rc, repr(out), repr(err))
if not (rc == 0 and out == "-0010\n"): fails += 1
rc, out, err = call(mod, "fb_compile", SRC3)
print("case3:", rc, repr(out), repr(err))
if not (rc == 1 and "NOPE" in err): fails += 1
print("WASM_CHECK", "FAIL" if fails else "PASS")
sys.exit(1 if fails else 0)
