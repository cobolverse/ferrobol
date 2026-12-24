//! Small dependency-free C API around the compiler + VM, used by the
//! in-browser playground (and by host integration tests). One compiled
//! program is "prepared" with `fb_compile`, then run with `fb_run` or
//! compiled to a WebAssembly module of its own with `fb_wasm`.
//!
//! Memory contract: all pointers/lengths refer to raw bytes in the
//! caller's memory (wasm linear memory for the browser build). Output
//! and error messages are UTF-8, NUL-free, length-prefixed by the out
//! parameters. Return code 0 = success, 1 = failure.

use std::cell::RefCell;

use crate::ast::Program;
use crate::bytecode::{compile_units, Compiled};
use crate::vm::VM;

thread_local! {
    /// Captured DISPLAY output since the last fb_run/fb_compile.
    static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    /// The currently prepared program (None after fb_free / fb_compile).
    static COMP: RefCell<Option<Compiled>> = const { RefCell::new(None) };
    /// The module the last fb_wasm built.
    static MODULE: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Push text into the captured output buffer (called by the VM's
/// DISPLAY sink on wasm32 builds; harmless elsewhere).
pub fn push_out(s: &str) {
    OUT.with(|o| o.borrow_mut().extend_from_slice(s.as_bytes()));
}

fn set_i32(p: *mut i32, v: i32) {
    if !p.is_null() {
        unsafe { *p = v; }
    }
}

fn copy_out(buf: *mut u8, max: i32, out_len: *mut i32) -> usize {
    let n = OUT.with(|o| {
        let o = o.borrow();
        let m = if max < 0 { 0 } else { max as usize };
        let take = o.len().min(m);
        if !buf.is_null() && take > 0 {
            unsafe { std::ptr::copy_nonoverlapping(o.as_ptr(), buf, take); }
        }
        take
    });
    set_i32(out_len, n as i32);
    OUT.with(|o| o.borrow_mut().clear());
    n
}

fn fail(err: *mut u8, err_len: *mut i32, msg: &str) -> i32 {
    let m = msg.as_bytes();
    if !err.is_null() {
        unsafe { std::ptr::copy_nonoverlapping(m.as_ptr(), err, m.len()); }
    }
    set_i32(err_len, m.len() as i32);
    1
}

/// Parse + compile `src` (len bytes, UTF-8 COBOL) and prepare it for
/// `fb_run`. The entry unit is the first one in the file. Returns 0 on
/// success; on failure writes the message to `err`/`err_len` and
/// returns 1.
///
/// # Safety
/// `src` must point to `len` readable bytes; `err`/`err_len` (when
/// non-null) must be writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_compile(
    src: *const u8,
    len: i32,
    err: *mut u8,
    err_len: *mut i32,
) -> i32 {
    OUT.with(|o| o.borrow_mut().clear());
    COMP.with(|c| *c.borrow_mut() = None);
    if src.is_null() || len <= 0 {
        return fail(err, err_len, "empty source");
    }
    let text = match std::str::from_utf8(unsafe { std::slice::from_raw_parts(src, len as usize) }) {
        Ok(t) => t,
        Err(_) => return fail(err, err_len, "source is not valid UTF-8"),
    };
    let comp = match prepare(text) {
        Ok(c) => c,
        Err(e) => return fail(err, err_len, &e),
    };
    COMP.with(|c| *c.borrow_mut() = Some(comp));
    0
}

/// Parse + compile in memory (host-testable core of `fb_compile`).
pub fn prepare(text: &str) -> Result<Compiled, String> {
    let progs: Vec<Program> = crate::lower::parse_text(text)?;
    if progs.is_empty() {
        return Err("no program unit in source".into());
    }
    // Browser builds always run the first unit; COPY expansion needs a
    // filesystem, so the playground compiles plain source only.
    compile_units(&progs, 0)
}

/// Run the prepared program. DISPLAY output (UTF-8) is copied to
/// `out`/`out_len` (truncated to `max_out` bytes). Returns 0 on a clean
/// run, 1 on a runtime error (message via `err`/`err_len`; output
/// produced before the error is still delivered).
///
/// # Safety
/// `out`/`err` (when non-null) must be writable for the reported
/// lengths; `out_len`/`err_len` (when non-null) must be writable i32s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_run(
    out: *mut u8,
    max_out: i32,
    out_len: *mut i32,
    err: *mut u8,
    err_len: *mut i32,
) -> i32 {
    OUT.with(|o| o.borrow_mut().clear());
    let mut rc = 0;
    COMP.with(|c| {
        let cb = c.borrow();
        let Some(comp) = cb.as_ref() else {
            fail(err, err_len, "no program prepared (call fb_compile first)");
            rc = 1;
            return;
        };
        let mut comp = comp.clone();
        crate::keep::keep_ints(&mut comp);
        let mut vm = VM::new(&comp);
        match vm.run() {
            Ok(()) => {
                copy_out(out, max_out, out_len);
            }
            Err(e) => {
                // deliver partial output, then the error message
                copy_out(out, max_out, out_len);
                fail(err, err_len, &format!("runtime error: {}", e));
                rc = 1;
            }
        }
    });
    rc
}

/// Compile the prepared program to a WebAssembly module of its own.
/// Returns 0 on success: the module is `fb_wasm_len` bytes at
/// `fb_wasm_ptr`, valid until the next fb_wasm or fb_free. On failure
/// writes the message to `err`/`err_len` and returns 1.
///
/// # Safety
/// `err`/`err_len` (when non-null) must be writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_wasm(err: *mut u8, err_len: *mut i32) -> i32 {
    let built = COMP.with(|c| match c.borrow().as_ref() {
        Some(comp) => crate::wasm::build(comp),
        None => Err("no program prepared (call fb_compile first)".into()),
    });
    match built {
        Ok(m) => {
            MODULE.with(|b| *b.borrow_mut() = m);
            0
        }
        Err(e) => fail(err, err_len, &e),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn fb_wasm_ptr() -> *const u8 {
    MODULE.with(|b| b.borrow().as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn fb_wasm_len() -> i32 {
    MODULE.with(|b| b.borrow().len() as i32)
}

/// Drop the prepared program (frees its data on the next compile).
#[unsafe(no_mangle)]
pub extern "C" fn fb_free() {
    COMP.with(|c| *c.borrow_mut() = None);
    MODULE.with(|b| *b.borrow_mut() = Vec::new());
    OUT.with(|o| o.borrow_mut().clear());
}
