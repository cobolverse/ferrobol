// The native back end must build programs the VM accepts, even ones that
// never end: these are only built, not run.
#![cfg(not(target_arch = "wasm32"))]
use ferrobol::{bytecode, lower, native};

fn builds(name: &str, src: &str) {
    let progs = lower::parse_text(src).expect("parses");
    let comp = bytecode::compile_units(&progs, 0).expect("compiles");
    let dir = std::env::temp_dir().join(format!("ferrobol-native-build-{}-{}", name, std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let r = native::build_native_exe(&comp, &dir.join("p.obj"), &dir.join("p.exe"));
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(e) = r {
        panic!("{}: native build error: {}", name, e);
    }
}

// issue 29: a paragraph whose last statement performs itself is one block
// that jumps back to its own start
#[test]
fn paragraph_that_performs_itself() {
    builds("selfperf", "       IDENTIFICATION DIVISION.
       PROGRAM-ID. N3.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 N PIC 9(2) VALUE 0.
       PROCEDURE DIVISION.
       A-PARA.
           PERFORM B-PARA.
           STOP RUN.
       B-PARA.
           ADD 1 TO N.
           DISPLAY N.
           PERFORM B-PARA.
");
}

#[test]
fn paragraph_that_goes_to_itself() {
    builds("selfgoto", "       IDENTIFICATION DIVISION.
       PROGRAM-ID. N4.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 N PIC 9(2) VALUE 0.
       PROCEDURE DIVISION.
       A-PARA.
           ADD 1 TO N.
           DISPLAY N.
           GO TO A-PARA.
");
}
