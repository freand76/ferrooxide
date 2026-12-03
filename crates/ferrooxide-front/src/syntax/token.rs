//! Tokens of the parser: the lexer's tokens with keywords classified and the
//! SystemVerilog operators the lexer splits joined again (only when the parts are
//! adjacent in the source, so `# #` stays two tokens).

use super::kw::Kw;
use crate::lexer::{self, Number, Tok};
use crate::Result;
use std::collections::HashMap;

/// A token of the parser.
#[derive(Clone, Debug, PartialEq)]
pub enum T {
    /// a keyword
    Kw(Kw),
    /// a name (escaped names without the backslash)
    Ident(String),
    /// a system name (`$display`)
    SysIdent(String),
    /// an integer literal
    Num(Number),
    /// a real literal
    Real(f64),
    /// a time literal: value and unit (power of ten of seconds)
    Time(f64, i32),
    /// `1step`
    Step,
    /// a string literal
    Str(String),
    /// an operator or punctuation
    Punct(&'static str),
    /// a directive from the preprocessor (`__fx_timescale`, `__fx_nettype`, `__fx_uncdrive`,
    /// `__fx_keywords`, `__fx_resetall`)
    Directive(String),
    /// the end of the text
    Eof,
}

/// A token with where it is.
#[derive(Clone, Debug)]
pub struct Token {
    /// what it is
    pub t: T,
    /// its line in the preprocessed text
    pub line: u32,
    /// the column (from 1) in the preprocessed text
    pub col: u32,
    /// its start in the preprocessed text (byte offset)
    pub pos: u32,
    /// its end in the preprocessed text (byte offset)
    pub end: u32,
}

/// Operators made of several old tokens: (parts, joined).
const JOINS: &[(&[&str], &str)] = &[
    (&["#", "-", "#"], "#-#"),
    (&["#", "=", "#"], "#=#"),
    (&["+", "*", ">"], "+*>"),
    (&["-", "*", ">"], "-*>"),
    (&["#", "#"], "##"),
    (&["|", "->"], "|->"),
    (&["|=", ">"], "|=>"),
    (&["<", "->"], "<->"),
    (&["->", ">"], "->>"),
    (&[":", "="], ":="),
    (&[":", "/"], ":/"),
    (&["@", "@"], "@@"),
    (&["+=", ">"], "+=>"),
    (&["-=", ">"], "-=>"),
    (&["=", ">"], "=>"),
    (&["*", ">"], "*>"),
];

/// The attribute instances `(* ... *)` of a text, which are not tokens of the grammar: by
/// the index of the token after them, the tokens of each (each ending with `T::Eof`).
pub type Attrs = HashMap<usize, Vec<Vec<Token>>>;

/// Lex preprocessed text into the parser's tokens and the attribute instances between them.
pub fn lex(text: &str, fname: &str) -> Result<(Vec<Token>, Attrs)> {
    let mut attrs = Attrs::new();
    let toks = convert(lexer::lex(text, fname)?, &mut attrs);
    Ok((toks, attrs))
}

/// The parser's tokens of the lexer's: keywords classified, split operators joined. The
/// attribute instances go to `attrs` (by the index of the token after them).
pub fn convert(toks: Vec<lexer::Token>, attrs: &mut Attrs) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::with_capacity(toks.len());
    let mut i = 0;
    'next: while i < toks.len() {
        let tk = &toks[i];
        if let Tok::Attr(inner) = &tk.tok {
            let end = inner.last().map_or(tk.end, |t| t.end);
            let mut v = convert(inner.clone(), &mut Attrs::new());
            v.push(Token { t: T::Eof, line: tk.line, col: 0, pos: end, end });
            attrs.entry(out.len()).or_default().push(v);
            i += 1;
            continue;
        }
        if let Tok::Punct(_) = tk.tok {
            for (parts, joined) in JOINS {
                if i + parts.len() <= toks.len()
                    && parts.iter().enumerate().all(|(k, p)| {
                        matches!(toks[i + k].tok, Tok::Punct(q) if q == *p) && (k == 0 || toks[i + k - 1].end == toks[i + k].pos)
                    })
                {
                    let last = &toks[i + parts.len() - 1];
                    out.push(Token { t: T::Punct(joined), line: tk.line, col: 0, pos: tk.pos, end: last.end });
                    i += parts.len();
                    continue 'next;
                }
            }
        }
        // `1step`
        if let (Tok::Num(n), Some(next)) = (&tk.tok, toks.get(i + 1)) {
            if n.digits == "1" && !n.based && next.pos == tk.end && matches!(&next.tok, Tok::Ident(s) if s == "step") {
                out.push(Token { t: T::Step, line: tk.line, col: 0, pos: tk.pos, end: next.end });
                i += 2;
                continue;
            }
        }
        let t = match &tk.tok {
            // an escaped name (`\module `) is never a keyword: the old lexer drops the backslash,
            // the source position tells
            Tok::Ident(s) if tk.end - tk.pos == s.len() as u32 => match Kw::lookup(s) {
                Some(k) => T::Kw(k),
                None if s.starts_with("__fx_") => T::Directive(s.clone()),
                None => T::Ident(s.clone()),
            },
            Tok::Ident(s) => T::Ident(s.clone()),
            Tok::SysIdent(s) => T::SysIdent(s.clone()),
            Tok::Num(n) => T::Num(n.clone()),
            Tok::Real(r) => T::Real(*r),
            Tok::Time(v, e) => T::Time(*v, *e),
            Tok::Str(s) => T::Str(s.clone()),
            Tok::Punct(p) => T::Punct(p),
            Tok::Attr(_) => unreachable!("attributes are taken above"),
            Tok::Eof => T::Eof,
        };
        out.push(Token { t, line: tk.line, col: 0, pos: tk.pos, end: tk.end });
        i += 1;
    }
    out
}
