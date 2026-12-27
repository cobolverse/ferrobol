# Ferrobol — a COBOL compiler in Rust

[![tests](https://github.com/cobolverse/ferrobol/actions/workflows/test.yml/badge.svg)](https://github.com/cobolverse/ferrobol/actions/workflows/test.yml)

**🌐 Live site:** [cobolverse.github.io/ferrobol](https://cobolverse.github.io/ferrobol/)
— features, demo output & benchmarks

A compiler for a practical subset of COBOL. It has **three backends**:

```
source (.cbl) -> cobfront (source formats, COPY/REPLACE, parser)
              -> lower (ferrobol's AST) -> semantic pass
              -> codegen (stack bytecode)
                  |-> built-in VM runtime            (ferrobol prog.cbl)
                  |-> Cranelift IR -> COFF -> .exe   (ferrobol prog.cbl --native)
                  |-> WebAssembly module -> .wasm    (ferrobol prog.cbl --wasm)
```

The front end is [cobfront](https://github.com/cobolverse/cobfront), the
COBOL parser shared with cobol2rust and crustsmith, built with its
`ferrobol` extensions (area-B `*` comments, no column 72, `FD` anywhere
and `FD ... STATUS IS`, functions without `FUNCTION`, `WHEN 1, 2`, ...).
`src/lower.rs` turns cobfront's AST into ferrobol's and rejects, with a
line number, anything the code generator doesn't support. cobfront is a
cargo git dependency pinned to one commit (`rev` in `Cargo.toml`), with
its default features off so only the library is built. To move to a
newer cobfront, change `rev` and run `cargo update -p cobfront`.

## Usage

```
ferrobol prog.cbl             # compile to bytecode and run on the VM
ferrobol prog.cbl --asm       # compile and disassemble the bytecode
ferrobol prog.cbl --native    # compile to a native x64 .exe and run it
ferrobol prog.cbl --wasm      # compile to a small WebAssembly module, prog.wasm
ferrobol prog.cbl -O0         # any of these, without the bytecode optimizer
```

The bytecode optimizer folds constants, drops unreachable code and keeps
numbers whose digits nothing looks at as machine integers. It is on by default
(`-O1`); `-O0` turns it off, to find out whether a wrong answer is its fault. A program prints the same either way: `scripts/run_linux_tests.sh`
checks that on the test programs, and crustsmith on random ones.

`--native` writes `<prog>.obj` and `<prog>.exe` next to the source and
runs the executable. The native path uses Cranelift to emit machine
code and links it with the Rust toolchain's bundled `lld-link` against
the self-contained `libkernel32` import library — the resulting `.exe`
is a standalone PE64 binary that needs no runtime of any kind.

On Linux, `--native` writes an ELF program instead (still named
`<prog>.exe`, beside `<prog>.obj`): the same machine code, linked by the
system C compiler (`cc`, or `$CC`) against the C library. The six kernel32
functions the generated code calls (GetStdHandle, WriteFile, CreateFileA,
ReadFile, CloseHandle, ExitProcess) become small local functions over
`write`, `read`, `open`/`creat`, `close` and `exit`, and a `main` runs the
program. `scripts/run_tests.sh` runs both backends on Linux as on Windows.

## WebAssembly

`--wasm` compiles a program to one self-contained module, with neither the
compiler nor the VM inside: hello world is 318 bytes, `demo.cbl` 1,261, and
the largest program in the test suite about 3.5 KB. In a page:

```html
<script type="module">
  import { runCobol } from './cobol-wasm.js';   // docs/cobol-wasm.js
  const { exitCode } = await runCobol(fetch('prog.wasm'), {
    stdout: text => document.body.append(text),
  });
</script>
```

- **WASI:** the module is a WASI preview 1 command that imports only what it
  uses (hello world: `fd_write`), so `wasmtime prog.wasm` works too. For
  files, give the runtime a directory (`wasmtime --dir . prog.wasm`);
  `cobol-wasm.js` keeps files in memory, in the `files` Map it takes and
  returns.
- **Calling JavaScript:** a `CALL` that no program unit answers imports the
  function of that name from the `env` module. `runCobol(module, { functions:
  { multiply: (a, b) => a * b } })` supplies it. `BY VALUE` passes a 32-bit
  integer, `BY REFERENCE` the address of the item's bytes in the module's
  memory; the result is a 32-bit integer, or a `BigInt` when `RETURNING` an
  8-byte item. A misspelled program name is therefore reported when the module
  is loaded, not when it is compiled.
- **How it's built** (`src/wasm/`): each `PERFORM`ed paragraph and `CALL`ed
  unit becomes a WebAssembly function, with its jumps nested into blocks and
  loops (`flow.rs`). Numbers whose bytes nothing else can see live in
  WebAssembly globals instead of being decoded from their digits each time.
  The run-time routines are WebAssembly text (`rt.wat`), assembled by
  ferrobol itself (`asm.rs`) and linked in only when used, so there are no
  tools or crates to install and the playground can compile to `.wasm` too.
- Output is the VM's, byte for byte, with one exception: bytes that aren't
  ASCII, such as `HIGH-VALUE`, are written as they are (as the native back
  end and GnuCOBOL do), where the VM writes them as UTF-8.

`scripts/run_wasm_tests.sh` checks every program of the suite against the
VM's reference, under `cobol-wasm.js` and under Node's WASI;
`node --test wasm/host.test.mjs` checks what only a host can show.

## Browser playground

The library also compiles to `wasm32-unknown-unknown` and runs entirely
client-side: open **docs/playground.html** (live on the GitHub Pages site)
to write and run COBOL in the browser — no server, no install. The wasm
build exposes a few C functions (`fb_compile`, `fb_run`, `fb_wasm`,
`fb_free`, ...) that the page drives over raw pointers; its **Compile to
.wasm** button makes a module as `--wasm` does, runs it and offers it for
download; `cargo test` covers the same API on the host
(`tests/browser_api.rs`). COPY is unavailable in the browser build, file I/O
works only in compiled modules, and the first program unit is the entry.
Rebuild the artifact with `scripts/build_playground_wasm.sh`; CI warns when
the committed `docs/ferrobol.wasm` drifts from a fresh build.

## Build
```
cargo build --release       # binary at target/release/ferrobol
```

## Supported COBOL subset

**Divisions:** IDENTIFICATION DIVISION (PROGRAM-ID), DATA DIVISION
(WORKING-STORAGE SECTION, optional FILE SECTION with `FD` entries),
PROCEDURE DIVISION.

**Data:** `PIC X(n)` (alphanumeric), `PIC 9(n)`, `PIC 9(n)V99`,
`99V99` (fixed-point decimals), `VALUE` clauses (literals or other
variables), and `88`-level condition names (`VALUE n`, `VALUE n THRU m`,
`VALUE "literal"`). Alphanumerics are space-padded to fixed length and
displayed in full, trailing spaces included; numerics are zero-padded
per the PIC on display (a signed PIC shows `+` or `-` in front) and
stored as exact integers at the field's own decimal places (up to 18
digits; an i64 whose scale the compiler knows). `USAGE INDEX` items
(numeric, subscript-friendly) and `REDEFINES` overlays are supported.
Fixed-size binary usages carry their size in place of a `PIC`:
`BINARY-CHAR` (3 digits), `BINARY-SHORT` / `SIGNED-SHORT` /
`UNSIGNED-SHORT` (5), `BINARY-LONG` / `SIGNED-INT` / `UNSIGNED-INT` (10),
`BINARY-DOUBLE` / `BINARY-LONG-LONG` / `BINARY-C-LONG` / `SIGNED-LONG`
(19 signed, 20 unsigned); values past 18 digits overflow the i64.
A store fits the value to the receiving `PIC` the way COBOL does
without `ROUNDED`: decimal places the field lacks are truncated and
high-order integer digits it can't hold are dropped (`COMPUTE Q = 7 / 2`
into `PIC 9(9)` holds 3, `MOVE 1234` into `PIC 99` holds 34).
A REDEFINES pair that overlays an alphanumeric field with a numeric one
shares **true storage bytes**: the numeric value lives in the alnum
member's buffer as zoned decimal (`PIC 9`/`S9` with EBCDIC-style
overpunch signs — digits 1-9 map to `A`-`I`, 0 to `{`) or COMP-3 packed
decimal (digit nibbles plus a low-order sign nibble, `C`/`D`), and
storing to either member re-encodes or strict-decodes through the
shared buffer (garbage decodes to 0). Same-kind pairs (numeric/numeric,
alnum/alnum) keep value-copy sync. Hex literals `X'4D4341'` (even
number of hex digits only) give raw byte values — for `VALUE` clauses
and MOVEs. REDEFINES on OCCURS tables and chained redefinitions are
rejected at compile time.
A data item declared `EXTERNAL` (or inside an `EXTERNAL` record) is one
storage shared by every program unit in the file that declares it; the
declarations must agree.

**Storage:** both backends lay data out in one byte array the way
GnuCOBOL does. A group item is its subordinate items' bytes (`MOVE`,
`DISPLAY` and compares see the whole record), an `OCCURS` group is a
table of records (`P-NAME(I)` addresses one field of entry I), a
`REDEFINES` shares its target's bytes and may be longer than it, and
`BINARY`/`COMP`/`COMP-4` items are big-endian two's complement while
`COMP-5` and `BINARY-CHAR`/`-SHORT`/`-LONG`/`-DOUBLE` are machine
(little-endian) words. Reference modification works for reading and
writing: `LINE-TEXT(P:N)`, `LINE-TEXT(P + 5:)`, `ENTRY-TXT(I)(2:1)`,
`MOVE "abc" TO BUF(4:3)`, with each slice bounds-checked. The native
backend reads and writes the same bytes: its storage starts as the VM's
initial bytes, and a numeric item loads and stores through its USAGE
(machine words inline, zoned and packed decimal through rt_unpack and
rt_pack). An item whose bytes nothing in the program can see (no group
`MOVE`, `REDEFINES`, `STRING`, `CALL` and so on touches it) needs no digits:
`src/keep.rs` moves it out of that layout and makes it a machine integer.
`--wasm` does the same in its own way, with WebAssembly globals.

**Statements:**
- `DISPLAY` (strings, variables, numbers; multiple items per line)
- `MOVE x TO y` (with type coercion both ways)
- `ADD a b TO c`, `SUBTRACT a b FROM c` (multiple operands, literals),
  and the `GIVING` forms: `ADD a b GIVING c` (c = a + b),
  `ADD a TO b GIVING c` (c = a + b, b unchanged),
  `SUBTRACT a FROM b GIVING c` (c = b − a)
- `COMPUTE x = a + b * (c - d) / e` (parens, unary minus, exact decimals)
- Intrinsic functions in COMPUTE expressions: `LENGTH(x)`, `INTEGER(x)`, `MAX(a,b,...)`, `MIN(a,b,...)`, `SUM(a,b,...)`, `MEAN(a,b,...)`, `NUMVAL(s)`, `MOD(a,b)`, `REM(a,b)`, `ABS(x)`, `STORED-CHAR-LENGTH(x)` (results truncated, consistent with `/`)
- Intrinsic functions anywhere an operand goes (`MOVE`, `DISPLAY`,
  `STRING`, conditions, `PERFORM ... UNTIL`, `CALL` arguments), the
  above plus `TRIM(x [LEADING|TRAILING])`, `UPPER-CASE(x)` and
  `LOWER-CASE(x)`: the result is computed into a hidden item just
  before the statement (before every test, in a loop condition). A
  `TRIM` result shows without its trailing spaces in `DISPLAY` and
  `STRING`, and `LENGTH(FUNCTION TRIM(x))` counts only what is left.
- `OCCURS n TIMES` tables with runtime subscripts: `ELEM(I)` reads
  (`DISPLAY T(I)`, `MOVE T(I) TO X`), and `COMPUTE ELEM(I) = ...` /
  `MOVE ... TO ELEM(I)` write, bounds-checked (1..=n) on both backends
- Nested (multi-dimensional) tables: `GRID PIC 9(2) OCCURS 3 TIMES
  OCCURS 4 TIMES` with `GRID(I,J)` or `GRID(I)(J)` access anywhere a
  subscripted item is allowed; every subscript is bounds-checked against
  its own dimension (`subscript out of range` runtime error otherwise).
- `IF / ELSE / END-IF`, including `IS EQUAL TO`, `IS GREATER THAN`,
  `NOT`, 88-level condition names, and compound conditions with
  `AND` / `OR` / parentheses (`IF (A > B) AND (C < D) OR NOT (...)`;
  AND binds tighter than OR, as in COBOL); either side of a comparison
  may be arithmetic (`IF BLEN + MV <= 1000`)
- `PERFORM para`, `PERFORM n TIMES`, `PERFORM ... UNTIL cond`,
  `PERFORM ... VARYING v FROM a BY b UNTIL cond [AFTER ...]` (`BY` may
  be negative), inline or naming a paragraph (`PERFORM para UNTIL cond`)
- `GO TO para`, `GOBACK`, `STOP RUN`, `CONTINUE` / `NEXT SENTENCE`,
  paragraphs with fall-through
- `RETURN-CODE` (`PIC S9(9)`, no declaration needed): its value when the
  run ends is the process exit status
- `EXIT PARAGRAPH` (jump to the end of the current paragraph: a
  PERFORMed paragraph returns, a fallen-into one continues with the next),
  `EXIT PERFORM` / `EXIT PERFORM CYCLE` inside inline `PERFORM n TIMES` /
  `PERFORM UNTIL` / `PERFORM VARYING` loops (CYCLE still steps the
  VARYING variable), and `EXIT PROGRAM` (GOBACK in a called unit,
  ignored in the entry unit). PROCEDURE DIVISION `SECTION`s: `PERFORM`
  of a section runs all its paragraphs, and sections fall through like
  paragraphs. `EXIT SECTION` is a compile error.
- `EVALUATE v WHEN ... ALSO ... WHEN OTHER END-EVALUATE`
- `STRING a DELIMITED BY SIZE b DELIMITED BY SPACE "c" INTO dst`
- `UNSTRING src DELIMITED BY "," INTO w1 w2 w3 ... TALLYING IN cnt`
- `INSPECT v TALLYING n FOR ALL "x"`,
  `INSPECT v REPLACING ALL "x" BY "y"` and
  `INSPECT v CONVERTING "abc" TO "ABC"` (literals of equal length; a
  conversion whose TO characters are later FROM characters is refused)
- `SET cond TO TRUE` stores an 88-level name's (first) value into its
  parent item
- `SET idx TO n`, `SET idx UP BY n`, `SET idx DOWN BY n` — index-style
  assignment; index items are plain numeric variables, so `T(IDX)`
  subscripts work directly. String operands are rejected.
- `ROUNDED` on `COMPUTE` / `ADD` / `SUBTRACT` / `MULTIPLY` / `DIVIDE`:
  the result is rounded to the receiving field's decimal places (half
  away from zero), e.g. `COMPUTE B = A / 3 ROUNDED` with `B PIC 9(3)`
- `USAGE COMP-3` / `PACKED-DECIMAL` on numeric items: parsed and
  validated (alphanumeric items are a compile error). Values are held
  at the field's decimal places like any number; when the item participates in
  a byte-level REDEFINES pair the shared buffer uses true packed-byte
  storage (digit nibbles + low-order sign nibble `C`/`D`).
- `COPY bookname [REPLACING ...].` — copybooks are searched in the
  including file's directory, then its `copybooks/` subdir, then
  `$COBCPY`, as `NAME`, `NAME.cpy`, `NAME.cbl`, ...; COPYs may nest, and
  `REPLACE` / `COPY ... REPLACING` work (cobfront's preprocessor). Line
  numbers in errors are those of the file the statement is in.
- Multi-unit programs and `CALL`: one source file may contain several
  `IDENTIFICATION DIVISION` units, each with its own `LINKAGE SECTION`
  of `CALL` parameters. `CALL 'name' USING [BY REFERENCE|BY CONTENT]
  arg, ... [RETURNING field]` statically links another unit in the
  same file; `BY REFERENCE` (the default) copies the argument back on
  return, `BY CONTENT` copies in only, and `RETURNING` binds an extra
  by-reference output. The entry unit is the one whose `PROGRAM-ID`
  matches the file name (else the first unit); uncalled units are
  eliminated as dead code. `GOBACK` inside a called unit returns to
  its caller; `STOP RUN` always ends the run. Arity and
  numeric/alphanumeric mismatches are compile errors. An argument may
  be a literal (`CALL 'P' USING "text" 42 X'0A'`): it is passed from
  hidden storage holding its value, always by content.
- `CALL` of a C function (VM on Linux): a `CALL "name"` that no unit in
  the file answers calls the C function of that name in the running
  process, as `cobc -fstatic-call` does, with up to 8 arguments. `BY
  VALUE` passes the item's integer value, `BY REFERENCE` the address of
  its bytes (of the slice for `WB(WPOS:AVAIL)`), and `RETURNING` takes
  the C `int` result (all 64 bits into an 8-byte item); without
  `RETURNING` the result goes to `RETURN-CODE`. That is enough for a
  socket server: the HTTP Arena coffee pot (socket, bind, epoll, accept4,
  recv, send, fork) runs on the VM. `scripts/run_linux_tests.sh` runs the
  VM suite plus `linux/`, and CI runs it on ubuntu-latest. The native
  backend on Linux imports the C functions by name and calls them
  directly. On Windows such a CALL is refused.
- File I/O: `OPEN INPUT f`, `OPEN OUTPUT f`, `WRITE rec`,
  `READ f [INTO rec] [AT END ...] [NOT AT END ...] [END-READ]` (without
  `INTO` the record is read into the FD's own record; each `AT END`
  phrase holds one statement in ferrobol's dialect), `CLOSE f`, with `FD f STATUS IS area`
  two-character FILE STATUS (`00` ok, `10` end-of-file, `35` file not
  found / already open, `30` open failed); `WRITE rec FROM x` moves
  `x` into the record first

**Case:** keywords and identifiers are case-insensitive (upper-cased).

## Optimizer

A constant-folding pass runs before codegen on both backends: runs of
literal operands are folded with their arithmetic ops, cascading over
whole chains (`2 * 3 + 4 * 5 - 10 / 2` compiles to a single constant
push). Jump and call targets are remapped; division by zero is never
folded so its runtime check is preserved.

## Semantics notes

- A line whose first non-blank character is `*` is a comment, in any
  column (ferrobol's dialect). So an expression continued onto a line
  that starts with `*` is read as a comment line; break it before
  another operator instead.
- Figurative constants (`SPACE`, `ZERO`, `HIGH-VALUE`, `LOW-VALUE`,
  `QUOTE`, singular or plural) fill the item they are moved to and pad
  to the other side of a comparison; `MOVE ALL "x"` fills the receiver.
  `DISPLAY SPACE` shows one space.

- Decimals are exact: `VALUE 37.50` * `VALUE 25.00` = `937.50`, no
  floating-point rounding. Division by zero is a runtime error.
- A LINKAGE item `PIC X ANY LENGTH` takes the length of its CALL
  argument. Calls are linked statically, so that length is fixed at
  compile time: every call must pass the same length (a compile error
  otherwise), and a parameter no call reaches is one character.
- `PERFORM para` pushes a return address; the paragraph's final `Ret`
  pops it (or halts/falls through when the call stack is empty), which
  mirrors COBOL's fall-through paragraph behavior.
- Runtime errors (type mismatches, div-by-zero, unknown identifiers)
  are reported as `runtime error: ... (line N)` with exit code 1 —
  byte-identical on both backends (statements nested inside an
  `IF`/`PERFORM`/`EVALUATE` body report the enclosing statement's
  line). Parse errors carry the position too:
  `parse error: prog.cbl:10:12: error: cobfront: ...` from the parser,
  `parse error: line 10: PERFORM ... THRU is not supported` for syntax
  that parses but that ferrobol doesn't compile.
- The VM and the native backend produce **byte-identical output** for
  every program in the test suite.

- Files are named by `SELECT ... ASSIGN TO "name"` (else after their
  `FD`). With `ORGANIZATION IS LINE SEQUENTIAL` a record is a line: it is
  written without its trailing spaces and ended by a line feed, and read
  up to the next line feed (a carriage return before it dropped), cut to
  the record or padded with spaces. `RECORD IS VARYING ... DEPENDING
  ON n` writes each record after a 4-byte length (as GnuCOBOL does) and
  a READ sets `n`. Other files are plain fixed-length-record files:
  `OPEN OUTPUT` creates/truncates, `OPEN INPUT` requires the file to
  exist, records are written and read as raw `len`-byte buffers, and
  `AT END` fires when a read hits end-of-file. The native backend
  talks to Win32 `CreateFileA` / `ReadFile` / `WriteFile` /
  `CloseHandle`; the VM uses `std::fs`.
- **FILE STATUS:** `FD name STATUS IS area.` names a two-character
  area (`PIC X(2)`) that receives the I/O code instead of the runtime
  aborting: `00` success, `10` end-of-file on read, `35` file not
  found (or not open), `30` other I/O error. Without a STATUS area a
  failed open still aborts (VM prints the OS error, native exits 1).
  `fstat.cbl` exercises every code path on both backends.

## Performance

`bench.cbl` runs a 10,000,000-iteration loop (`ADD` + `COMPUTE`):

| | wall time | per iteration |
|---|---|---|
| bytecode VM (compile + run) | ~350 ms | ~35 ns |
| native exe (run only) | ~25 ms | ~2.5 ns |

The native backend is ~14x faster on the loop itself; the full
compile + link + run pipeline takes ~130 ms end-to-end. `ferrobol --native`
compiles and links a standalone PE executable in ~100 ms with no MSVC
or MinGW installation — it uses `rust-lld` and a self-contained
kernel32 import library from the Rust GNU toolchain.

## Files

- `src/lower.rs`, `src/ast.rs` — cobfront's AST to ferrobol's
- `src/bytecode.rs` — stack-bytecode codegen + disassembler
- `src/vm.rs` — bytecode VM runtime
- `src/native.rs` — Cranelift native backend (x64 Windows, COFF + lld-link; x64 Linux, ELF + cc)
- `src/wasm/` — WebAssembly backend; `docs/cobol-wasm.js` runs its modules in a page
- `src/main.rs` — CLI driver
- `demo.cbl` — payroll demo (arithmetic, loops, conditionals)
- `filedemo.cbl`, `tf1.cbl`, `twm.cbl`, `torg.cbl`, `fstat.cbl` — file
  I/O demos (round-trip, minimal write, two-file copy, FD clause
  tolerance, FILE STATUS codes)
- `bench.cbl` — VM-vs-native benchmark (10M-iteration loop)
- `t.cbl`, `t2.cbl`, `t3.cbl`, `t4.cbl`, `t5.cbl`, `t88.cbl`, `ks.cbl`,
  `neg.cbl`, `sc.cbl`, `stress.cbl`, `giving.cbl` (GIVING arithmetic
  forms), `condlog.cbl` (AND/OR/NOT conditions), `nullsent.cbl`
  (NEXT SENTENCE), `unaryneg.cbl` (unary minus), `figconst.cbl`
  (figurative constants, `INDEXED BY`), `copyrepl.cbl` (`COPY ...
  REPLACING`, `REPLACE`) — feature tests
- `scripts/run_tests.sh` — regression runner: every `*.cbl` through
  both backends, diffed against saved `*_vm.txt` / `*_nat2.txt`
  outputs; saves references for new programs automatically
- `scripts/badline.cbl` — intentionally broken program used to check
  that parse errors report source line numbers
