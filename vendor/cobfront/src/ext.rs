//! Extensions: syntax that GnuCOBOL rejects but a tool in the family accepts.
//!
//! cobfront is checked against `cobc`, so by default it reads what cobc reads
//! and nothing more. ferrobol and cobol2rust grew their own dialects before
//! cobfront existed, each with tests that depend on them. Each extension is a
//! switch, off by default; [`Extensions::ferrobol`] and
//! [`Extensions::cobol2rust`] turn on what each tool's programs use, and
//! [`Extensions::all`] turns on everything (the two presets don't conflict).
//!
//! Where an extension has a standard equivalent, the AST holds the standard
//! form (the table in the README says which), so a back end needs no special
//! case and `cobfront print` writes COBOL that cobc accepts.

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct Extensions {
    // ---- reading the source
    /// Fixed format: a line whose first non-blank character is `*` (not `*>`)
    /// is a comment wherever it starts, not just in column 7.
    pub star_comment_any_column: bool,
    /// Fixed format (when guessed): read lines whole, past column 72.
    pub no_column_72: bool,
    /// `--` at the start of a line or after a space, outside a literal,
    /// comments out the rest of the line.
    pub dash_comments: bool,

    // ---- words and operators
    /// `!=` is `<>`.
    pub bang_equals: bool,
    /// Reserved words that may name data items here (`STATUS` in ferrobol).
    pub nonreserved: Vec<String>,
    /// Intrinsic functions written without `FUNCTION`: `LENGTH(X)`. A name in
    /// this list followed by `(` is a function call unless the program
    /// declares a data item of that name.
    pub implicit_functions: Vec<String>,

    // ---- DATA DIVISION
    /// Items at levels 02-49 with no 01 above them are records of their own.
    pub top_level_any_level: bool,
    /// `FD`/`SD` entries in WORKING-STORAGE, LOCAL-STORAGE or LINKAGE (and a
    /// DATA DIVISION without FILE SECTION).
    pub fd_anywhere: bool,
    /// `FD f [FILE] STATUS IS x`: the file status on the FD itself.
    pub fd_status: bool,
    /// `88 C VALUE ANY`: a condition that is always true.
    pub value_any: bool,
    /// `X OCCURS 3 TIMES OCCURS 4 TIMES`: a second OCCURS on one entry is a
    /// second dimension (`DataItem::inner_occurs`).
    pub repeated_occurs: bool,

    // ---- PROCEDURE DIVISION
    /// `T(I)(J)` is `T(I, J)` (a group with a `:` is still reference modification).
    pub chained_subscripts: bool,
    /// `SUBTRACT a b GIVING c`: no FROM; c = 0 - a - b.
    pub subtract_without_from: bool,
    /// `MULTIPLY a INTO b GIVING c` is `MULTIPLY a BY b GIVING c`.
    pub multiply_into_giving: bool,
    /// `COMPUTE X = expr ROUNDED`: ROUNDED after the expression rounds every target.
    pub compute_trailing_rounded: bool,
    /// EVALUATE: several values after one WHEN (`WHEN 20, 30`, and `WHEN 20
    /// ALSO 30` with a single subject) are alternatives, as if each had its
    /// own WHEN line.
    pub when_alternatives: bool,
    /// EVALUATE: `WHEN 6 IS GREATER THAN 5` under a value subject is a
    /// condition of its own, not a value to compare the subject with.
    pub when_condition: bool,
    /// `UNSTRING x DELIMITED BY SIZE`: the whole source is one field.
    pub unstring_by_size: bool,
    /// `AT END para-name` (READ, RETURN, SEARCH): GO TO that paragraph.
    pub at_end_paragraph: bool,
    /// `READ F AT END MOVE 1 TO E` then more statements: the AT END phrase
    /// holds only the one statement after it (ferrobol), not everything up
    /// to the period or END-READ.
    pub at_end_one_statement: bool,
    /// `PERFORM UNTIL c WITH TEST AFTER` and `PERFORM VARYING ... UNTIL c
    /// WITH TEST AFTER`: the TEST phrase after the loop condition.
    pub test_after_last: bool,
    /// `ON SIZE ERROR` on STRING and UNSTRING means `ON OVERFLOW`.
    pub size_error_on_string: bool,
    /// `SEARCH t [VARYING i] WHERE cond statements [AT END ...]` (or `KEY IS
    /// cond`): a single condition with no WHEN.
    pub search_where: bool,
    /// SEARCH ALL with several WHENs, and AT END after the WHENs (in any SEARCH).
    pub search_lenient: bool,
    /// `UNSTRING ... INTO A B COUNTS IN C1 C2`: Ci is 1 if the i-th receiving
    /// field got data, else 0 (`Stmt::Unstring::counts`).
    pub unstring_counts: bool,
    /// A paragraph header ends the sentence before it even without a period:
    /// `ADD 1 TO I` then `P.` on the next line is a paragraph P, where cobc
    /// reads `P` as a second receiving item (or a file, after OPEN).
    pub paragraph_ends_sentence: bool,
}

/// The functions ferrobol accepts without `FUNCTION`.
const FERROBOL_FUNCTIONS: &[&str] = &["LENGTH", "INTEGER", "MAX", "MIN", "SUM", "MEAN", "NUMVAL"];

impl Extensions {
    /// GnuCOBOL's syntax only (the default).
    pub fn none() -> Self {
        Extensions::default()
    }

    /// What ferrobol's programs use.
    pub fn ferrobol() -> Self {
        Extensions {
            star_comment_any_column: true,
            no_column_72: true,
            nonreserved: vec!["STATUS".into()],
            implicit_functions: FERROBOL_FUNCTIONS.iter().map(|s| s.to_string()).collect(),
            top_level_any_level: true,
            fd_anywhere: true,
            fd_status: true,
            paragraph_ends_sentence: true,
            at_end_one_statement: true,
            value_any: true,
            repeated_occurs: true,
            chained_subscripts: true,
            subtract_without_from: true,
            multiply_into_giving: true,
            compute_trailing_rounded: true,
            when_alternatives: true,
            unstring_by_size: true,
            ..Default::default()
        }
    }

    /// What cobol2rust's programs use.
    pub fn cobol2rust() -> Self {
        Extensions {
            no_column_72: true,
            dash_comments: true,
            bang_equals: true,
            compute_trailing_rounded: true,
            when_alternatives: true,
            when_condition: true,
            at_end_paragraph: true,
            test_after_last: true,
            size_error_on_string: true,
            search_where: true,
            search_lenient: true,
            unstring_counts: true,
            paragraph_ends_sentence: true,
            ..Default::default()
        }
    }

    /// Every extension.
    pub fn all() -> Self {
        let f = Self::ferrobol();
        let c = Self::cobol2rust();
        let mut nonreserved = f.nonreserved.clone();
        nonreserved.extend(c.nonreserved.iter().cloned());
        let mut implicit_functions = f.implicit_functions.clone();
        implicit_functions.extend(c.implicit_functions.iter().cloned());
        Extensions {
            star_comment_any_column: true,
            no_column_72: true,
            dash_comments: true,
            bang_equals: true,
            nonreserved,
            implicit_functions,
            top_level_any_level: true,
            fd_anywhere: true,
            fd_status: true,
            value_any: true,
            repeated_occurs: true,
            chained_subscripts: true,
            subtract_without_from: true,
            multiply_into_giving: true,
            compute_trailing_rounded: true,
            when_alternatives: true,
            when_condition: true,
            unstring_by_size: true,
            at_end_paragraph: true,
            at_end_one_statement: true,
            test_after_last: true,
            size_error_on_string: true,
            search_where: true,
            search_lenient: true,
            unstring_counts: true,
            paragraph_ends_sentence: true,
        }
    }

    /// A preset by name: `none`, `ferrobol`, `cobol2rust`, `all`.
    pub fn preset(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "none" | "cobc" | "gnucobol" => Self::none(),
            "ferrobol" => Self::ferrobol(),
            "cobol2rust" => Self::cobol2rust(),
            "all" => Self::all(),
            _ => return None,
        })
    }

    pub fn any(&self) -> bool {
        *self != Self::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_is_the_union() {
        let a = Extensions::all();
        for p in [Extensions::ferrobol(), Extensions::cobol2rust()] {
            assert!(p.nonreserved.iter().all(|w| a.nonreserved.contains(w)));
            assert!(p.implicit_functions.iter().all(|w| a.implicit_functions.contains(w)));
        }
        assert!(!Extensions::none().any());
        assert!(Extensions::preset("ferrobol").unwrap().fd_status);
        assert!(Extensions::preset("nope").is_none());
    }
}
