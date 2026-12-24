// Host-side tests for the browser API — the same code paths the wasm32
// build exposes to the playground (fb_compile / fb_run over raw pointers).
use ferrobol::wasm_api as api;

fn run_src(src: &str) -> (i32, Vec<u8>, Vec<u8>) {
    let mut err = vec![0u8; 4096];
    let mut err_len = 0i32;
    let crc = unsafe {
        api::fb_compile(src.as_ptr() as *const u8, src.len() as i32,
                        err.as_mut_ptr(), &mut err_len)
    };
    if crc != 0 {
        // keep the compile error message; there is no program to run
        err.truncate(err_len as usize);
        return (crc, vec![], err);
    }
    let mut out = vec![0u8; 65536];
    let mut out_len = 0i32;
    let rrc = unsafe {
        api::fb_run(out.as_mut_ptr(), out.len() as i32, &mut out_len,
                    err.as_mut_ptr(), &mut err_len)
    };
    out.truncate(out_len as usize);
    err.truncate(err_len as usize);
    (if crc != 0 { crc } else { rrc }, out, err)
}

#[test]
fn hello_world() {
    let src = "       IDENTIFICATION DIVISION.\n       PROGRAM-ID. HELLO.\n       PROCEDURE DIVISION.\n           DISPLAY \"HELLO WASM\".\n           STOP RUN.\n";
    let (rc, out, _) = run_src(src);
    assert_eq!(rc, 0);
    assert_eq!(out, b"HELLO WASM\n");
}

#[test]
fn call_across_units() {
    let src = "       IDENTIFICATION DIVISION.\n       PROGRAM-ID. CALLTEST.\n       DATA DIVISION.\n       WORKING-STORAGE SECTION.\n       01 A PIC S9(4) VALUE -5.\n       01 C PIC S9(4).\n       PROCEDURE DIVISION.\n           CALL 'DOUBLE' USING BY REFERENCE A RETURNING C.\n           DISPLAY C.\n           STOP RUN.\n       IDENTIFICATION DIVISION.\n       PROGRAM-ID. DOUBLE.\n       DATA DIVISION.\n       LINKAGE SECTION.\n       01 D-IN PIC S9(4).\n       01 D-OUT PIC S9(4).\n       PROCEDURE DIVISION.\n           COMPUTE D-OUT = D-IN * 2.\n           GOBACK.\n";
    let (rc, out, _) = run_src(src);
    assert_eq!(rc, 0);
    assert_eq!(out, b"-0010\n");
}

#[test]
fn compile_error_reported() {
    let src = "       IDENTIFICATION DIVISION.\n       PROGRAM-ID. X.\n       PROCEDURE DIVISION.\n           CALL 'NOPE' USING A.\n           STOP RUN.\n";
    let (rc, _, err) = run_src(src);
    assert_eq!(rc, 1);
    assert!(String::from_utf8_lossy(&err).contains("NOPE"), "{:?}", err);
}

#[test]
fn compiles_to_a_module() {
    let src = "       IDENTIFICATION DIVISION.\n       PROGRAM-ID. HELLO.\n       PROCEDURE DIVISION.\n           DISPLAY \"HELLO WASM\".\n           STOP RUN.\n";
    let mut err = vec![0u8; 4096];
    let mut err_len = 0i32;
    // nothing prepared yet on this thread
    assert_eq!(unsafe { api::fb_wasm(err.as_mut_ptr(), &mut err_len) }, 1);
    assert_eq!(unsafe { api::fb_compile(src.as_ptr(), src.len() as i32, err.as_mut_ptr(), &mut err_len) }, 0);
    assert_eq!(unsafe { api::fb_wasm(err.as_mut_ptr(), &mut err_len) }, 0);
    let m = unsafe { std::slice::from_raw_parts(api::fb_wasm_ptr(), api::fb_wasm_len() as usize) };
    assert!(m.starts_with(b"\0asm\x01\0\0\0"));
    assert!(m.windows(11).any(|w| w == b"HELLO WASM\n"));
    api::fb_free();
    assert_eq!(api::fb_wasm_len(), 0);
}
