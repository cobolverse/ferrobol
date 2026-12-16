//! cobfront: one COBOL front end for every tool in the family.
//!
//! ```text
//! bytes --source--> program text --lexer--> text-words --preprocess--> tokens --parser--> AST
//!        (fixed/free,              (literals,           (COPY ... REPLACING,
//!         continuation)             PICTURE, EXEC)       REPLACE, :TAG:)
//! ```
pub mod diag;
pub mod ext;
pub mod lexer;
pub mod preprocess;
pub mod source;

pub use diag::{Diagnostic, Pos, Severity};
pub mod ast;
pub mod parser;
pub mod picture;
pub mod printer;
pub mod resolve;
pub mod visit;

pub use ext::Extensions;
pub use preprocess::{CopyLoader, FsLoader, MemLoader, Options, Preprocessed};

/// The whole front end, from text to AST.
pub struct Parsed {
    pub unit: ast::SourceUnit,
    pub pre: Preprocessed,
    /// Preprocessor and parser diagnostics, in that order.
    pub diagnostics: Vec<Diagnostic>,
}

impl Parsed {
    pub fn has_errors(&self) -> bool {
        diag::has_errors(&self.diagnostics)
    }
    /// Diagnostics as `file:line:col: severity: message` lines.
    pub fn render_diagnostics(&self) -> Vec<String> {
        self.diagnostics.iter().map(|d| d.render(&self.pre.files)).collect()
    }
}

/// Preprocess and parse source text. `path` names the file in diagnostics
/// and is where COPY starts looking.
pub fn parse_source(text: &str, path: &str, loader: &mut dyn CopyLoader, opts: &Options) -> Parsed {
    let mut pre = preprocess::preprocess(text, path, loader, opts);
    let (unit, pdiags) = parser::parse_with(&pre.tokens, &opts.ext);
    let mut diagnostics = std::mem::take(&mut pre.diagnostics);
    diagnostics.extend(pdiags);
    if opts.resolve_names {
        // a missing copybook's names are unknown, so only procedures and files are checked
        let complete = pre.copies.iter().all(|c| c.file.is_some());
        diagnostics.extend(resolve::check_names_with(&unit, complete));
    }
    Parsed { unit, pre, diagnostics }
}

/// Preprocess and parse a file, finding copybooks on disk.
pub fn parse_file(
    path: &std::path::Path,
    include_dirs: &[std::path::PathBuf],
    opts: &Options,
) -> std::io::Result<Parsed> {
    let bytes = std::fs::read(path)?;
    let text = source::decode(&bytes);
    let mut loader = FsLoader {
        include_dirs: include_dirs.to_vec(),
        ..Default::default()
    };
    Ok(parse_source(&text, &path.display().to_string(), &mut loader, opts))
}
