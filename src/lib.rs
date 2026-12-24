//! Ferrobol — a compiler for a practical subset of COBOL, as a library.
//!
//! Front end: cobfront (git dependency: source formats, COPY, parser) ->
//! `lower` (ferrobol's AST) -> `bytecode` (codegen).
//! Back ends: `vm` and `wasm` (a standalone WebAssembly module) always, and
//! `native` (Cranelift -> standalone exe) on host targets only. The
//! `wasm32-unknown-unknown` build exposes the compiler + VM through a small
//! C API in `wasm_api` for the in-browser playground; the VM has no file I/O
//! there.

pub mod ast;
pub mod bytes;
pub mod bytecode;
pub mod keep;
pub mod lower;
pub mod vm;
pub mod wasm;
pub mod wasm_api;

#[cfg(not(target_arch = "wasm32"))]
pub mod native;

/// DISPLAY output sink. Native builds print to stdout; the browser build
/// captures into the wasm_api thread-local output buffer.
/// Write true raw bytes to the program output. Used for hex literals and
/// byte-level REDEFINES buffers: on native this writes the bytes verbatim;
/// on wasm the lossy rendering is captured for the playground output log.
pub fn emit_bytes(b: &[u8]) {
    #[cfg(target_arch = "wasm32")]
    crate::wasm_api::push_out(&String::from_utf8_lossy(b));
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::io::Write;
        let stdout = std::io::stdout();
        let mut h = stdout.lock();
        let _ = h.write_all(b);
        let _ = h.flush();
    }
}

pub fn emit_out(s: &str) {
    #[cfg(target_arch = "wasm32")]
    crate::wasm_api::push_out(s);
    #[cfg(not(target_arch = "wasm32"))]
    {
        // also capture so host-side tests of the browser API can read it
        crate::wasm_api::push_out(s);
        print!("{}", s);
    }
}
