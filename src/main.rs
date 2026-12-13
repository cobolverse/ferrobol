// ferrobol — a compiler for a practical subset of COBOL, written in Rust.
//
//   ferrobol prog.cbl          compile and run (VM backend)
//   ferrobol prog.cbl --asm    compile and disassemble the bytecode
//
// Modules: lexer -> parser (AST) -> bytecode (CG) -> vm | native (Cranelift).

mod ast;
mod bytecode;
mod lexer;
mod native;
mod parser;
mod vm;

use std::env;
use std::path::Path;

use crate::bytecode::{compile_units, disasm};
use crate::lexer::Lexer;
use crate::parser::Parser;
use crate::vm::VM;

// ============================== COPY preprocessor ==============================

/// Expand `COPY bookname.` statements by textual inclusion. Books are
/// searched as `<NAME>.cpy` in the directory of the including file, then
/// in its `copybooks/` subdirectory. Nested COPYs expand recursively
/// (max depth 16). The scan is textual and case-insensitive; `COPY ...`
/// REPLACING is not supported.
fn expand_copies(text: &str, dir: &Path, depth: u32) -> Result<String, String> {
    if depth > 16 {
        return Err("COPY nesting deeper than 16".to_string());
    }
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    loop {
        // find the next COPY keyword at a word boundary
        let mut start = None;
        let mut i = pos;
        while i + 4 <= b.len() {
            if b[i..i + 4].eq_ignore_ascii_case(b"COPY") {
                let edge = |k: usize| {
                    !b[k].is_ascii_alphanumeric() && b[k] != b'-'
                };
                let before_ok = i == 0 || edge(i - 1);
                let after_ok = i + 4 >= b.len() || edge(i + 4);
                if before_ok && after_ok {
                    start = Some(i);
                    break;
                }
            }
            i += 1;
        }
        let Some(start) = start else {
            out.push_str(&text[pos..]);
            break;
        };
        // COPY <name> .
        let mut j = start + 4;
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        let nstart = j;
        while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'-' || b[j] == b'_') {
            j += 1;
        }
        if j == nstart {
            return Err("COPY without a book name".to_string());
        }
        let name = &text[nstart..j];
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        if j >= b.len() || b[j] != b'.' {
            return Err(format!("COPY {}: expected '.' after the book name", name));
        }
        // locate the book: <dir>/<NAME>.cpy, then <dir>/copybooks/<NAME>.cpy
        let upper = name.to_uppercase();
        let mut found = None;
        for cand in [
            dir.join(format!("{}.cpy", upper)),
            dir.join(format!("{}.cpy", name)),
            dir.join("copybooks").join(format!("{}.cpy", upper)),
        ] {
            if cand.is_file() {
                found = Some(cand);
                break;
            }
        }
        let book = found.ok_or_else(|| {
            format!(
                "COPY {}: no {}.cpy found in {} (or its copybooks/ subdir)",
                name,
                upper,
                dir.display()
            )
        })?;
        let content = std::fs::read_to_string(&book).map_err(|e| {
            format!("COPY {}: cannot read {}: {}", name, book.display(), e)
        })?;
        let book_dir = book.parent().unwrap_or(dir).to_path_buf();
        let expanded = expand_copies(&content, &book_dir, depth + 1)?;
        out.push_str(&text[pos..start]);
        out.push_str(&expanded);
        pos = j + 1;
    }
    Ok(out)
}

// ============================== main ==============================

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut src_path = None;
    let mut asm = false;
    let mut native = false;
    let mut no_run = false;
    for a in &args {
        match a.as_str() {
            "--asm" | "-asm" => asm = true,
            "--native" | "-native" => native = true,
            "--no-run" | "-no-run" => no_run = true,
            _ => src_path = Some(a.clone()),
        }
    }
    let Some(path) = src_path else {
        eprintln!("usage: ferrobol <file.cbl> [--asm] [--native] [--no-run]");
        std::process::exit(2);
    };
    let src = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: cannot read {}: {}", path, e);
            std::process::exit(1);
        }
    };

    let src = match expand_copies(
        &src,
        Path::new(&path).parent().unwrap_or(Path::new(".")),
        0,
    ) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("copy error: {}", e);
            std::process::exit(1);
        }
    };

    let (toks, lines) = match Lexer::new(&src).run() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("lex error: {}", e);
            std::process::exit(1);
        }
    };
    let progs = match Parser::new(toks, lines).parse_all() {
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
    let comp = match compile_units(&progs, entry) {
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

    if asm {
        disasm(&comp);
        return;
    }

    if native {
        let pb = std::path::PathBuf::from(&path);
        let obj = pb.with_extension("obj");
        let exe = pb.with_extension("exe");
        match native::build_native_exe(&comp, &obj, &exe) {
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
}
