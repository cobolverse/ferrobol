//! Ferrobol — a compiler for a practical subset of COBOL, as a library.
//!
//! Front end: `lexer` -> `parser` (AST) -> `bytecode` (codegen).
//! Back ends: `vm` (always) and `native` (Cranelift -> standalone exe,
//! host targets only). The `wasm32-unknown-unknown` build exposes the
//! compiler + VM through a small C API in `wasm_api` for the in-browser
//! playground; file I/O is not available there.

pub mod ast;
pub mod bytecode;
pub mod lexer;
pub mod parser;
pub mod vm;
pub mod wasm_api;

#[cfg(not(target_arch = "wasm32"))]
pub mod native;

/// DISPLAY output sink. Native builds print to stdout; the browser build
/// captures into the wasm_api thread-local output buffer.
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
