use crate::{Error, Result};

/// An integer literal as written.
#[derive(Clone, Debug, PartialEq)]
pub struct Number {
    /// the size (`8'hff`: 8; None: unsized)
    pub size: Option<u32>,
    /// `'s`: signed (an unbased decimal is signed too)
    pub signed: bool,
    /// 2, 8, 10, 16. Unbased decimal literals have base 10 and `based == false`.
    pub base: u32,
    /// written with a base (`'b`, `'h`, ...)
    pub based: bool,
    /// lowercase digits, underscores removed ('?' mapped to 'z').
    pub digits: String,
    /// SV unbased-unsized fill literal: '0 '1 'x 'z
    pub fill: bool,
}

/// The kind of a token.
#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    /// a name (an escaped name without its backslash)
    Ident(String),
    /// a system name (`$display`)
    SysIdent(String),
    /// an integer literal
    Num(Number),
    /// a real literal
    Real(f64),
    /// a time literal (`10ns`, `2.5us`): the value and the unit as a power of ten of seconds
    Time(f64, i32),
    /// a string literal (escapes resolved)
    Str(String),
    /// an operator or punctuation (`PUNCTS`)
    Punct(&'static str),
    /// an attribute instance `(* ... *)`: the tokens between the parentheses
    Attr(Vec<Token>),
    /// the end of the text
    Eof,
}

/// A token with where it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    /// what it is
    pub tok: Tok,
    /// its line in the preprocessed text
    pub line: u32,
    /// byte offsets of the token's start and end in the preprocessed text (adjacency of
    /// punctuation for the SystemVerilog operators, columns)
    pub pos: u32,
    /// (see `pos`)
    pub end: u32,
}

/// The operators and punctuation, longest first (the lexer takes the first that matches).
const PUNCTS: &[&str] = &[
    "<<<=", ">>>=", "===", "!==", "<<<", ">>>", "<<=", ">>=", "==?", "!=?", "**", "==", "!=", "<=", ">=", "&&",
    "||", "<<", ">>", "~&", "~|", "~^", "^~", "+:", "-:", "->", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=",
    "++", "--", "::", "+", "-", "*", "/", "%", "<", ">", "=", "!", "&", "|", "^", "~", "?", ":", ";", ",", ".",
    "(", ")", "[", "]", "{", "}", "#", "@", "'", "$",
];

/// The tokens of preprocessed text (`fname`: for messages); ends with `Tok::Eof`.
pub fn lex(text: &str, fname: &str) -> Result<Vec<Token>> {
    let s = text.as_bytes();
    let mut i = 0;
    let mut line = 1u32;
    let mut toks = Vec::new();
    let err = |msg: String, line: u32| Error { msg, file: fname.to_string(), line };

    while i < s.len() {
        let c = s[i];
        if c == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // comments (normally removed by the preprocessor)
        if c == b'/' && i + 1 < s.len() && s[i + 1] == b'/' {
            while i < s.len() && s[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if c == b'/' && i + 1 < s.len() && s[i + 1] == b'*' {
            i += 2;
            while i + 1 < s.len() && !(s[i] == b'*' && s[i + 1] == b'/') {
                if s[i] == b'\n' {
                    line += 1;
                }
                i += 1;
            }
            i += 2;
            continue;
        }
        // attributes (* ... *) — but not @(*)
        if c == b'(' && i + 1 < s.len() && s[i + 1] == b'*' {
            let mut j = i + 2;
            while j < s.len() && s[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < s.len() && s[j] != b')' {
                let (st, first) = (i, line);
                i += 2;
                while i + 1 < s.len() && !(s[i] == b'*' && s[i + 1] == b')') {
                    if s[i] == b'\n' {
                        line += 1;
                    }
                    i += 1;
                }
                // (the inner tokens placed where they are in the whole text)
                let inner_end = i.min(s.len());
                let mut inner = lex(&text[st + 2..inner_end], fname).map_err(|e| err(e.msg, e.line + first - 1))?;
                inner.pop();
                for t in &mut inner {
                    t.line += first - 1;
                    t.pos += st as u32 + 2;
                    t.end += st as u32 + 2;
                }
                i = (i + 2).min(s.len());
                toks.push(Token { tok: Tok::Attr(inner), line: first, pos: st as u32, end: i as u32 });
                continue;
            }
        }
        let start = i as u32;
        if c.is_ascii_alphabetic() || c == b'_' {
            let st = i;
            while i < s.len() && (s[i].is_ascii_alphanumeric() || s[i] == b'_' || s[i] == b'$') {
                i += 1;
            }
            let word = &text[st..i];
            toks.push(Token { tok: Tok::Ident(word.to_string()), line, pos: start, end: i as u32 });
            // a UDP table body does not tokenise like Verilog: keep it as raw text
            if word == "table" {
                if let Some(end) = text[i..].find("endtable") {
                    let raw = &text[i..i + end];
                    toks.push(Token { tok: Tok::Str(raw.to_string()), line, pos: i as u32, end: (i + end) as u32 });
                    line += raw.matches('\n').count() as u32;
                    i += end;
                }
            }
            continue;
        }
        if c == b'\\' {
            // escaped identifier
            i += 1;
            let st = i;
            while i < s.len() && !s[i].is_ascii_whitespace() {
                i += 1;
            }
            toks.push(Token { tok: Tok::Ident(text[st..i].to_string()), line, pos: start, end: i as u32 });
            continue;
        }
        if c == b'$' && i + 1 < s.len() && (s[i + 1].is_ascii_alphabetic() || s[i + 1] == b'_') {
            let st = i;
            i += 1;
            while i < s.len() && (s[i].is_ascii_alphanumeric() || s[i] == b'_' || s[i] == b'$') {
                i += 1;
            }
            toks.push(Token { tok: Tok::SysIdent(text[st..i].to_string()), line, pos: start, end: i as u32 });
            continue;
        }
        if c == b'"' {
            i += 1;
            let mut v = String::new();
            while i < s.len() && s[i] != b'"' {
                if s[i] == b'\\' && i + 1 < s.len() {
                    i += 1;
                    match s[i] {
                        b'n' => v.push('\n'),
                        b't' => v.push('\t'),
                        b'v' => v.push('\u{0b}'),
                        b'f' => v.push('\u{0c}'),
                        b'a' => v.push('\u{07}'),
                        b'x' if i + 1 < s.len() && s[i + 1].is_ascii_hexdigit() => {
                            i += 1;
                            let mut n = 0u32;
                            let mut k = 0;
                            while k < 2 && i < s.len() && s[i].is_ascii_hexdigit() {
                                n = n * 16 + (s[i] as char).to_digit(16).unwrap();
                                i += 1;
                                k += 1;
                            }
                            v.push(char::from_u32(n).unwrap_or('?'));
                            continue;
                        }
                        b'\\' => v.push('\\'),
                        b'"' => v.push('"'),
                        // backslash-newline: the string continues on the next line
                        b'\n' => line += 1,
                        b'0'..=b'7' => {
                            let mut n = 0u32;
                            let mut k = 0;
                            while k < 3 && i < s.len() && (b'0'..=b'7').contains(&s[i]) {
                                n = n * 8 + (s[i] - b'0') as u32;
                                i += 1;
                                k += 1;
                            }
                            v.push(char::from_u32(n).unwrap_or('?'));
                            continue;
                        }
                        // (a character other than ASCII: all its bytes)
                        o if o >= 0x80 => {
                            let ch = text[i..].chars().next().unwrap_or('?');
                            v.push(ch);
                            i += ch.len_utf8();
                            continue;
                        }
                        o => v.push(o as char),
                    }
                    i += 1;
                    continue;
                }
                if s[i] == b'\n' {
                    return Err(err("unterminated string".into(), line));
                }
                // (a character other than ASCII is copied whole: its UTF-8 bytes once)
                let ch = text[i..].chars().next().unwrap_or('?');
                v.push(ch);
                i += ch.len_utf8();
            }
            i += 1;
            toks.push(Token { tok: Tok::Str(v), line, pos: start, end: i as u32 });
            continue;
        }
        if c.is_ascii_digit() || (c == b'\'' && i + 1 < s.len() && is_base_start(&s[i + 1..])) {
            // after `#` a number is a delay: `#1 'h5` is the delay 1 and then 'h5
            let after_hash = matches!(toks.last(), Some(Token { tok: Tok::Punct("#"), .. }));
            let (mut tok, mut ni) = lex_number(text, i, after_hash).map_err(|m| err(m, line))?;
            // a time literal: an unsized number directly followed by a time unit
            let v = match &tok {
                Tok::Real(r) => Some(*r),
                Tok::Num(n) if !n.based && n.size.is_none() => n.digits.parse::<f64>().ok(),
                _ => None,
            };
            if let Some(v) = v {
                for (u, e) in [("ms", -3), ("us", -6), ("ns", -9), ("ps", -12), ("fs", -15), ("s", 0)] {
                    let end = ni + u.len();
                    if s[ni..].starts_with(u.as_bytes())
                        && !(end < s.len() && (s[end].is_ascii_alphanumeric() || s[end] == b'_' || s[end] == b'$'))
                    {
                        tok = Tok::Time(v, e);
                        ni = end;
                        break;
                    }
                }
            }
            i = ni;
            toks.push(Token { tok, line, pos: start, end: i as u32 });
            continue;
        }
        // SV fill literals '0 '1 'x 'z
        if c == b'\'' && i + 1 < s.len() && matches!(s[i + 1], b'0' | b'1' | b'x' | b'X' | b'z' | b'Z') {
            let d = (s[i + 1] as char).to_ascii_lowercase();
            toks.push(Token {
                tok: Tok::Num(Number { size: None, signed: false, base: 2, based: true, digits: d.to_string(), fill: true }),
                line,
                pos: start,
                end: start + 2,
            });
            i += 2;
            continue;
        }
        let mut matched = false;
        for p in PUNCTS {
            if s[i..].starts_with(p.as_bytes()) {
                toks.push(Token { tok: Tok::Punct(p), line, pos: start, end: start + p.len() as u32 });
                i += p.len();
                matched = true;
                break;
            }
        }
        if !matched {
            return Err(err(format!("unexpected character '{}'", c as char), line));
        }
    }
    toks.push(Token { tok: Tok::Eof, line, pos: s.len() as u32, end: s.len() as u32 });
    Ok(toks)
}

/// `s` starts the base of a based literal (`b`, `sh`, ... after the apostrophe).
pub(crate) fn is_base_start(s: &[u8]) -> bool {
    let mut k = 0;
    if k < s.len() && (s[k] == b's' || s[k] == b'S') {
        k += 1;
    }
    k < s.len() && matches!(s[k], b'b' | b'B' | b'o' | b'O' | b'd' | b'D' | b'h' | b'H')
}

/// Lex a number literal at byte `i` (`after_hash`: a delay, where `#1step` and time units may
/// follow): the token and the index after it.
fn lex_number(text: &str, mut i: usize, after_hash: bool) -> std::result::Result<(Tok, usize), String> {
    let s = text.as_bytes();
    let mut size = None;
    if s[i].is_ascii_digit() {
        let st = i;
        while i < s.len() && (s[i].is_ascii_digit() || s[i] == b'_') {
            i += 1;
        }
        let dec: String = text[st..i].chars().filter(|&c| c != '_').collect();
        // real?
        if i < s.len() && (s[i] == b'.' && i + 1 < s.len() && s[i + 1].is_ascii_digit() || s[i] == b'e' || s[i] == b'E')
        {
            let mut j = i;
            if s[j] == b'.' {
                j += 1;
                while j < s.len() && (s[j].is_ascii_digit() || s[j] == b'_') {
                    j += 1;
                }
            }
            if j < s.len() && (s[j] == b'e' || s[j] == b'E') {
                j += 1;
                if j < s.len() && (s[j] == b'+' || s[j] == b'-') {
                    j += 1;
                }
                while j < s.len() && s[j].is_ascii_digit() {
                    j += 1;
                }
            }
            let t: String = text[st..j].chars().filter(|&c| c != '_').collect();
            let v: f64 = t.parse().map_err(|_| format!("bad real literal {t}"))?;
            return Ok((Tok::Real(v), j));
        }
        // look ahead for a base
        let mut j = i;
        while j < s.len() && (s[j] == b' ' || s[j] == b'\t') && !after_hash {
            j += 1;
        }
        if j < s.len() && s[j] == b'\'' && is_base_start(&s[j + 1..]) {
            size = Some(dec.parse::<u32>().map_err(|_| "bad size".to_string())?);
            // (IEEE 1800-2017 5.7.1: the size is a nonzero constant)
            if size == Some(0) {
                return Err("a number with a size of zero".into());
            }
            i = j;
        } else {
            return Ok((
                Tok::Num(Number { size: None, signed: true, base: 10, based: false, digits: dec, fill: false }),
                i,
            ));
        }
    }
    // s[i] == '\''
    i += 1;
    let mut signed = false;
    if s[i] == b's' || s[i] == b'S' {
        signed = true;
        i += 1;
    }
    let base = match s[i].to_ascii_lowercase() {
        b'b' => 2,
        b'o' => 8,
        b'd' => 10,
        b'h' => 16,
        _ => return Err("bad base".into()),
    };
    i += 1;
    while i < s.len() && (s[i] == b' ' || s[i] == b'\t') {
        i += 1;
    }
    let st = i;
    while i < s.len() && (s[i].is_ascii_hexdigit() || matches!(s[i], b'_' | b'x' | b'X' | b'z' | b'Z' | b'?')) {
        i += 1;
    }
    let digits: String = text[st..i]
        .chars()
        .filter(|&c| c != '_')
        .map(|c| if c == '?' { 'z' } else { c.to_ascii_lowercase() })
        .collect();
    if digits.is_empty() {
        return Err("missing digits in based literal".into());
    }
    Ok((Tok::Num(Number { size, signed, base, based: true, digits, fill: false }), i))
}
