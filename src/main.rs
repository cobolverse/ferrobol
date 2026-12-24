// ferrobol — a compiler for a practical subset of COBOL, written in Rust.
//
//   ferrobol prog.cbl          compile and run (VM backend)
//   ferrobol prog.cbl --asm    compile and disassemble the bytecode
//   ferrobol prog.cbl --wasm   compile to prog.wasm
//   ferrobol prog.cbl -O0      any of these without the bytecode optimizer
//
// Modules: cobfront (parser crate) -> lower (AST) -> bytecode (CG) -> vm | native (Cranelift) | wasm.

use std::env;
use std::path::Path;

use ferrobol::bytecode::{compile_units_opt, disasm};
use ferrobol::vm::VM;

// ============================== main ==============================

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut src_path = None;
    let mut asm = false;
    let mut native = false;
    let mut wasm = false;
    let mut no_run = false;
    let mut optimize = true;
    for a in &args {
        match a.as_str() {
            "--asm" | "-asm" => asm = true,
            "--native" | "-native" => native = true,
            "--wasm" | "-wasm" => wasm = true,
            "--no-run" | "-no-run" => no_run = true,
            "-O0" => optimize = false,
            "-O1" => optimize = true,
            _ => src_path = Some(a.clone()),
        }
    }
    let Some(path) = src_path else {
        eprintln!("usage: ferrobol <file.cbl> [-O0 | -O1] [--asm] [--native] [--wasm] [--no-run]");
        std::process::exit(2);
    };
    // cobfront reads the file, expands COPY books (next to it, then in its
    // copybooks/ subdirectory) and parses; lower turns that into our AST
    let progs = match ferrobol::lower::parse_file(Path::new(&path)) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("parse error: {}", e);
            std::process::exit(1);
        }
    };
    // Entry unit: the one whose PROGRAM-ID matches the file name (without
    // extension, case-insensitive); otherwise the first unit in the file.
    let stem = Path::new(&path)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.to_uppercase())
        .unwrap_or_default();
    let entry = progs
        .iter()
        .position(|p| p.program_id.eq_ignore_ascii_case(&stem))
        .unwrap_or(0);
    let mut comp = match compile_units_opt(&progs, entry, optimize) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("codegen error: {}", e);
            std::process::exit(1);
        }
    };

    let n_data: usize = progs.iter().map(|p| p.data.len()).sum();
    let n_paras: usize = progs.iter().map(|p| p.paragraphs.len()).sum();
    if progs.len() == 1 {
        eprintln!(
            "compiled {} ({} data items, {} paragraphs, {} instructions)",
            progs[entry].program_id,
            n_data,
            n_paras,
            comp.ins.len()
        );
    } else {
        eprintln!(
            "compiled {} ({} data items, {} paragraphs, {} programs, {} instructions)",
            progs[entry].program_id,
            n_data,
            n_paras,
            progs.len(),
            comp.ins.len()
        );
    }

    // the WebAssembly back end places its own numbers
    if optimize && !wasm {
        ferrobol::keep::keep_ints(&mut comp);
    }

    if asm {
        disasm(&comp);
        return;
    }

    if wasm {
        let out = Path::new(&path).with_extension("wasm");
        let done = ferrobol::wasm::build(&comp)
            .and_then(|m| std::fs::write(&out, &m).map(|()| m.len()).map_err(|e| e.to_string()));
        match done {
            Ok(n) => eprintln!("wasm: {} ({} bytes)", out.display(), n),
            Err(e) => {
                eprintln!("wasm build error: {}", e);
                std::process::exit(1);
            }
        }
        return;
    }

    if native {
        let pb = std::path::PathBuf::from(&path);
        let obj = pb.with_extension("obj");
        let exe = pb.with_extension("exe");
        match ferrobol::native::build_native_exe(&comp, &obj, &exe) {
            Ok(()) => eprintln!("native: {} -> {}", obj.display(), exe.display()),
            Err(e) => {
                eprintln!("native build error: {}", e);
                std::process::exit(1);
            }
        }
        if no_run {
            return;
        }
        let exe_abs = exe.canonicalize().unwrap_or_else(|_| exe.clone());
        match std::process::Command::new(&exe_abs).status() {
            Ok(st) => std::process::exit(st.code().unwrap_or(1)),
            Err(e) => {
                eprintln!("cannot run {}: {}", exe.display(), e);
                std::process::exit(1);
            }
        }
    }

    if no_run {
        return;
    }
    let mut vm = VM::new(&comp);
    if let Err(e) = vm.run() {
        eprintln!("runtime error: {}", e);
        std::process::exit(1);
    }
    let rc = vm.exit_code();
    if rc != 0 {
        std::process::exit(rc);
    }
}
