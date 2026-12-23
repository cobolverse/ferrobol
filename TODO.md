# Ferrobol — status & next ideas

## Status (green)
- 43-program suite (86 backend runs) passes on both backends (stack VM + Cranelift native .exe), output identical; negative tests live in neg/ (must exit 1) and are automated in scripts/run_tests.sh. GitHub Actions CI (.github/workflows/test.yml) runs build + the whole suite on every push (windows-latest; GNU toolchain via rust-toolchain.toml).
- Dual backends: `ferrobol prog.cbl` (VM), `ferrobol prog.cbl --native` (standalone exe via rust-lld).
- Constant folding with jump/call target remapping (bytecode.rs: fold_constants).
- Intrinsics: LENGTH, INTEGER, MAX, MIN, SUM, MEAN, NUMVAL (numeric results scaled ×100).
- Subscripted MOVE targets and sources (T(I) on both sides).
- Subscripted DISPLAY items (DISPLAY T(I)).
- OCCURS DEPENDING ON (`OCCURS a TO b TIMES DEPENDING ON n`): runtime bound checks, VM + native.
- PIC adjacent-character repetition (`PIC XX`, `PIC XXX`) in both WORKING-STORAGE and record PIC clauses.
- OCCURS tables with runtime subscripts (LoadVarS/StoreVarS, bounds-checked on both backends).

## Done since last check
- WebAssembly back end (`--wasm`, src/wasm/): a program becomes one small WASI module, run in a page by docs/cobol-wasm.js; a CALL no unit answers imports a JavaScript function. scripts/run_wasm_tests.sh runs the suite, wasm/host.test.mjs the parts only a host shows. A new bytecode instruction needs an arm in src/wasm/mod.rs.
- READ with neither AT END nor NOT AT END jumped to itself and ended in "stack underflow"; test readbare.cbl
- Native: UNSTRING DELIMITED BY SPACE crashed (it used the space as an address), and storing a COMP-3 item could divide by zero; tests unstrsp.cbl, packpad.cbl
- EXIT PARAGRAPH / EXIT PERFORM [CYCLE] / EXIT PROGRAM: EXIT PARAGRAPH jumps to the paragraph's trailing Ret (a label placed when the paragraph ends), EXIT PERFORM [CYCLE] uses a loop-label stack for inline PERFORM TIMES/UNTIL, EXIT PROGRAM is GOBACK in a called unit and a no-op in the entry unit. EXIT SECTION and EXIT PERFORM outside a loop are compile errors. Output of exitpara.cbl matches GnuCOBOL 3.1.2 byte for byte; tests exitpara.cbl, neg/exitperf-outside.cbl, neg/exitsection.cbl
- ROUNDED clause: `ROUNDED` on COMPUTE/ADD/SUBTRACT/MULTIPLY/DIVIDE rounds the result to the receiving field's decimal places (half away from zero) via the new Ins::Round opcode; both backends; test rounded.cbl
- SET/INDEX: `SET v TO n`, `SET v UP BY n`, `SET v DOWN BY n` (desugared to MOVE/ADD/SUBTRACT in the parser); `USAGE INDEX` data clause accepted; string operands rejected (neg/setstr.cbl); test setidx.cbl
- REDEFINES: overlay items link in VarDecl (`link`); every named-variable store propagates via the new Ins::AliasCopy (converts Num<->Str per the partner's PIC); init values propagate in vm::init_values (shared by VM and native, later declaration wins); REDEFINES on OCCURS tables / unknown targets / chained redefinitions rejected at compile time; tests redef.cbl, neg/redef-unknown.cbl, neg/redef-table.cbl
- COPY book/replace: cobfront's preprocessor (COPY ... REPLACING and REPLACE included), searches source dir, copybooks/, then $COBCPY; tests copytest.cbl (nested), neg/copymiss.cbl
- Front end: cobfront (a cargo git dependency pinned by rev in Cargo.toml) parses with Extensions::ferrobol(); src/lower.rs lowers its AST and rejects what codegen lacks. Figurative constants are sized to what they meet (MOVE/compare), HIGH-VALUE/LOW-VALUE singular work, INDEXED BY names are numeric items; test figconst.cbl. Unary minus is 0 - x (it was (-1) * x, off by 100); test unaryneg.cbl
- Dead-code elimination: unreachable code removed (BFS reachability from pc 0 + jump/call targets), branch targets remapped; test dead.cbl
- Nested (multi-dimensional) OCCURS tables: `GRID OCCURS 3 TIMES OCCURS 4 TIMES`, accessed `GRID(I,J)` or `GRID(I)(J)`; per-dimension bounds checks via the new Ins::Raise opcode; flat index `1 + sum (idx_j-1)*stride_j` composed in codegen (VM/native subscript opcodes unchanged); tests nested.cbl, chained.cbl, neg/oob.cbl

- WASM backend + browser playground: the library builds for
  wasm32-unknown-unknown (cdylib) with a three-function C API
  (fb_compile/fb_run/fb_free, raw pointers, thread-local state, no deps);
  DISPLAY output routed through an emit_out sink (stdout natively, buffer
  in the browser). docs/playground.html runs COBOL client-side with sample
  programs; smoke-tested in wasmtime (scripts/wasm_check.py) and on the
  host (tests/browser_api.rs). CI builds the wasm target and warns when
  docs/ferrobol.wasm drifts (scripts/build_playground_wasm.sh). Cranelift
  deps are cfg-gated off wasm; native.rs is excluded there. Caveats: no
  file I/O / COPY in the browser, entry unit = first program.
- COMP-3 / PACKED-DECIMAL usage clauses: parsed on numeric items (before
  after PIC, with or without IS), flagged in DataItem.comp3, and validated
  — alphanumeric + COMP-3 is a compile error (neg/comp3-alnum.cbl);
  test comp3.cbl. Byte-level packing deferred to the byte-model item above.

- Native basic-block merging: consecutive non-terminating instructions share one Cranelift block; blocks start only at terminators, branch targets, and post-call; the Ret dispatch table is restricted to real call sites (fixes a dominance bug where fall-through edges broke raw values). Perf-neutral vs the pre-merge build (cranelift already folded fall-through pairs) — kept for the cleaner CFG (~1/3 the blocks). FERROBOL_DUMP=1 dumps text IR for debugging.
- Line-numbered diagnostics: every runtime error reports its source line on BOTH backends, byte-identically: `runtime error: division by zero (line 9)`. The parser records a line per paragraph statement; codegen carries a parallel `Compiled.lines` table through constant folding and DCE; the VM wraps run() to annotate the faulting pc; native rt_err grew a third `line` argument and now prints the "runtime error:" prefix itself (parity with the VM). Granularity: statements nested in IF/PERFORM/EVALUATE/AT-END bodies report the enclosing statement's line. Tests: errline.cbl (straight-line), lineloop.cbl (error inside a PERFORM loop).
- Repo hygiene: MIT LICENSE (Daniel Silverman), README CI badge, negative-test automation in run_tests.sh (every neg/*.cbl must exit non-zero on both backends).

- CALL statements / multi-unit programs: one source file may hold several
  IDENTIFICATION DIVISION units; LINKAGE SECTION declares a unit's CALL
  parameters; `CALL 'name' USING [BY REFERENCE|BY CONTENT] args
  [RETURNING out]` links units statically (entry unit = PROGRAM-ID
  matching the file name, else the first; uncalled units DCE'd away).
  GOBACK in a called unit returns to its caller, STOP RUN always ends
  the run; arity + numeric/alphanumeric mismatches are compile errors.
  VM: Frame enum + CALL_LIMIT; native: static callbinds table, 16-byte
  shadow frames, rt_bind_copy helper. Tests: calltest.cbl, entry2.cbl,
  neg/call-argc, neg/call-unknown, neg/call-type.
- VALUE clauses accept a leading minus sign; DATA DIVISION is optional
  (a unit may be just ID + PROCEDURE DIVISION).
- Hex literals: `X'4D4341'` (even digit count only) lex/parse to raw
  storage bytes usable in VALUE clauses, MOVEs, STRING, DISPLAY and
  comparisons; both backends carry the true bytes (Compiled.hexstrs).
  Tests hexlit.cbl, neg/badhex.cbl, neg/badhex2.cbl
- USAGE COMP-3 / PACKED-DECIMAL: parsed, validated (alnum items are a
  compile error) and given true packed-byte storage whenever the item
  participates in a byte-level REDEFINES pair (nibble digits + C/D sign).
- Byte-level REDEFINES: an alnum/numeric REDEFINES pair now shares its
  target's TRUE storage bytes (src/bytes.rs zoned+packed encode/decode,
  EBCDIC-style overpunch signs 1-9->A-I, 0->{). Detection runs after
  link resolution and before codegen; stores emit Ins::ByteSync which
  both backends lower (native: rt_pack/rt_unpack + block-splitting,
  ByteSync is a block terminator in the dispatch layout). MOVE string ->
  numeric member stays a numeric conversion; the raw-bytes rule applies
  to the alnum member. Same-kind pairs keep converting value-copy sync.
  Test bytere.cbl; redef.cbl references regenerated (true-byte output).

- Byte storage on the VM: vars are now offsets into one `mem: Vec<u8>`
  laid out like GnuCOBOL (groups = their children's bytes, OCCURS groups
  = tables of records, REDEFINES shares and may extend storage, BINARY
  big-endian, COMP-5/BINARY-xxx native little-endian). Reference
  modification (`X(s:l)`, `X(s:)`, `T(I)(s:l)`) on reads, conditions,
  DISPLAY and MOVE targets (Ins::LoadRef/StoreRef/DisplayPop). AliasCopy
  and ByteSync are no-ops on the VM since the bytes are shared. Native
  refuses these programs (Compiled.native_blocker); run_tests.sh checks
  that a NAME.vmonly program is refused. Tests records.cbl, refmod.cbl
  (output matches cobol2rust).

- SET cond TO TRUE (Stmt::SetTrue: store the 88's first value into its
  parent), INSPECT ... CONVERTING (desugared to one REPLACING ALL per
  character, refused when a TO character is a later FROM character), and
  arithmetic on either side of a comparison (Cond::CmpExpr). Test
  condset.cbl, output matches cobol2rust.

- CALL of C functions on the VM (Linux): an unknown CALL name is looked
  up with dlsym(RTLD_DEFAULT); Ins::PushAddr pushes an item's (or a
  slice's) address, Ins::CCall pops up to 8 i64 arguments and pushes the
  result (C int unless the RETURNING item is 8 bytes / >9 digits).
  stdout is flushed before each call so fork() copies no pending output.
  Native refuses these programs. linux/ccall.cbl (matches cobol2rust
  --static-call), scripts/run_linux_tests.sh, CI job linux-vm.
- Fixed: VM string compares trimmed every trailing whitespace character
  (Rust trim_end), so " " = X"0A" was true; now only spaces, as native's
  rt_trim_len does. Test trailws.cbl.
- Linux native target: on a Linux host the object is ELF, linked by cc
  (-no-pie) against the C library; GetStdHandle/WriteFile/CreateFileA/
  ReadFile/CloseHandle/ExitProcess are local WindowsFastcall shims over
  write/read/open+creat/close/exit, and `main` calls cobol_main. Output
  names stay .obj/.exe (a bare name can collide, e.g. neg vs neg/).
  run_tests.sh picks target/release/ferrobol on Linux; CI job `linux`.

- Native backend on the byte array: VarSlot takes VarDecl::off/size/
  usage, __vars starts as vm::init_mem, numerics load/store through
  ld_num/st_num (binary inline with bswap for big-endian; zoned/packed
  via rt_unpack/rt_pack), tables use the record stride. Reference
  modification pushes StTy::Dyn (run-time length). AliasCopy/ByteSync are
  no-ops, CALL binds convert inline (copy_slot) per call site, and C
  calls are SysV imports with i64 arguments. Fixed rt_unpack's overpunch
  ('A' is 1, not 0). The coffee pot runs native: 437/437, answers match.
  NAME.vmonly is no longer used by any test.

- Native speed (coffee pot, one CPU, pipelined: 126k -> 380k responses/s):
  Cranelift opt_level=speed; one-byte compares inline, and a slice with a
  literal length gets a static length (LoadRef after PushNum); binary items
  with no decimals load as unscaled whole numbers (StTy::Int) that
  Add/Sub/Mul, Cmp, jumps, subscripts, slices, C-call arguments and stores
  use without the x100 scaling (pop() still scales for everything else).
  FERROBOL_SRCMAP=file writes cobol_main's code ranges per bytecode
  instruction, to map a profiler's addresses back (see working notes).

## Next ideas (pick one)
- OCCURS DEPENDING ON inside a table of records.
- BINARY-DOUBLE displays 16 digits (the scaled-i64 model's limit);
  GnuCOBOL shows 20.
- REDEFINES on OCCURS tables (needs per-element alias propagation).
- SET with multiple targets (`SET a, b TO n`) and POINTER usage.
- Chained byte-level REDEFINES (A REDEFINES B REDEFINES C) — pairs are
  detected pairwise today; three-way chains are rejected.

## Gotchas learned
- Paragraph code is emitted per-chunk and concatenated; branch targets patched directly with paragraph-local positions are WRONG — always register fixups (Target::Label + new_label) so the layout bases get added.
- Compiled.lines must stay parallel to Compiled.ins: remap it in BOTH fold_constants and dce (first old instruction landing on a slot claims its line).
- rt_err takes 3 args (msgptr, msglen, line) since the diagnostics change — a missed call site fails the Cranelift verifier at compile time, not at runtime (grep `cx.call("rt_err"` when touching signatures).
- native.rs Ins arms run in () context — emit rt_err+retn(cx.c(1)), never Rust `return Err`.
- cranelift IntCC: SignedGreaterThan/SignedLessThan (no GreaterThan).
- All numerics scaled ×100 — LENGTH-style results need ×100.
- GOBACK emits Ins::Ret (not Halt) in non-entry units — gen_stmt checks
  CG.in_entry; a called unit's paragraphs always end in Ret, so falling
  off its end is safe (units are also separated by a Halt barrier).
- Native shadow-call frames are 16 bytes: [ret_idx, bind_site]; site
  -1 = paragraph call. The callbinds table layout is [count i64] +
  count * [src_off, dst_off, len, flags] (flag bit0 = bytes, bit1 =
  writeback), built in declare_all by scanning comp.ins.
- StoreVarS stack order: [value, index], index on top — pop index first.
- cx helpers: ld/st take ir::Value addresses; blk/at/brif/icmp(IntCC,..)/bor/sdiv/retn.
- edit_file new_string must be real content, never placeholders.
