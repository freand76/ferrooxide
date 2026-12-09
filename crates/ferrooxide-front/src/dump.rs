//! A readable, Verilog-like print of the AST (`--dump-ast`, parser snapshot tests).
//!
//! Every binary, unary and conditional expression is parenthesized, so the print shows the
//! tree's structure exactly. Loc numbers are left out (snapshots stay stable when comments
//! move); types appear as written.

use crate::ast::*;
use std::fmt::Write;

/// The modules in source order.
pub fn modules(mods: &[Module]) -> String {
    let mut p = Printer { out: String::new(), ind: 0 };
    for m in mods {
        p.module(m);
    }
    p.out
}

/// The print being built.
struct Printer {
    /// the text so far
    out: String,
    /// the indentation level
    ind: usize,
}

/// A number literal as written (size, base and digits).
pub fn number(n: &Number) -> String {
    if n.fill {
        return format!("'{}", n.digits);
    }
    if !n.based {
        return n.digits.clone();
    }
    let b = match n.base {
        2 => 'b',
        8 => 'o',
        16 => 'h',
        _ => 'd',
    };
    let size = n.size.map(|s| s.to_string()).unwrap_or_default();
    format!("{size}'{}{b}{}", if n.signed { "s" } else { "" }, n.digits)
}

/// How a unary operator is written.
fn unop(op: UnOp) -> &'static str {
    match op {
        UnOp::Plus => "+",
        UnOp::Neg => "-",
        UnOp::Not => "~",
        UnOp::LNot => "!",
        UnOp::RedAnd => "&",
        UnOp::RedOr => "|",
        UnOp::RedXor => "^",
        UnOp::RedNand => "~&",
        UnOp::RedNor => "~|",
        UnOp::RedXnor => "~^",
    }
}

/// How a binary operator is written.
fn binop(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Mod => "%",
        BinOp::Pow => "**",
        BinOp::And => "&",
        BinOp::Or => "|",
        BinOp::Xor => "^",
        BinOp::Xnor => "~^",
        BinOp::LAnd => "&&",
        BinOp::LOr => "||",
        BinOp::Eq => "==",
        BinOp::Ne => "!=",
        BinOp::CaseEq => "===",
        BinOp::CaseNe => "!==",
        BinOp::WildEq | BinOp::InsideEq => "==?",
        BinOp::WildNe => "!=?",
        BinOp::Lt => "<",
        BinOp::Le => "<=",
        BinOp::Gt => ">",
        BinOp::Ge => ">=",
        BinOp::Shl => "<<",
        BinOp::Shr => ">>",
        BinOp::AShl => "<<<",
        BinOp::AShr => ">>>",
    }
}

/// Expressions separated by `, `.
fn list(es: &[Expr]) -> String {
    es.iter().map(expr).collect::<Vec<_>>().join(", ")
}

/// Constraint items on one line, each ended by `;`.
pub fn citems(v: &[CItem]) -> String {
    let mut s = String::new();
    for it in v {
        s.push_str(&citem(it));
        s.push(' ');
    }
    s
}

/// A constraint item.
fn citem(it: &CItem) -> String {
    let soft = |b: bool| if b { "soft " } else { "" };
    let range = |(a, b): &(Expr, Option<Expr>)| match b {
        Some(b) => format!("[{}:{}]", expr(a), expr(b)),
        None => expr(a),
    };
    match it {
        CItem::Expr { soft: s, e } => format!("{}{};", soft(*s), expr(e)),
        CItem::Inside { soft: s, e, set } => format!("{}{} inside {{{}}};", soft(*s), expr(e), set.iter().map(range).collect::<Vec<_>>().join(", ")),
        CItem::Dist { soft: s, e, items } => {
            let v: Vec<String> = items
                .iter()
                .map(|d| format!("{} {} {}", range(&(d.lo.clone(), d.hi.clone())), if d.per_value { ":=" } else { ":/" }, expr(&d.weight)))
                .collect();
            format!("{}{} dist {{{}}};", soft(*s), expr(e), v.join(", "))
        }
        CItem::Implies(g, v) => format!("{} -> {{ {}}}", expr(g), citems(v)),
        CItem::If(g, a, b) => format!("if ({}) {{ {}}} else {{ {}}}", expr(g), citems(a), citems(b)),
        CItem::Foreach { arr, vars, items } => {
            let vs: Vec<&str> = vars.iter().map(|v| v.as_deref().unwrap_or("")).collect();
            format!("foreach ({}[{}]) {{ {}}}", expr(arr), vs.join(", "), citems(items))
        }
        CItem::Unique(v) => format!("unique {{{}}};", list(v)),
        CItem::SolveBefore => "solve ... before ...;".into(),
        CItem::DisableSoft(e) => format!("disable soft {};", expr(e)),
    }
}

/// A pattern of pattern matching, as written.
fn pattern(p: &MatchPattern) -> String {
    match p {
        MatchPattern::Var(n) => format!(".{n}"),
        MatchPattern::Wild => ".*".into(),
        MatchPattern::Expr(e) => expr(e),
        MatchPattern::Tagged(m, None) => format!("tagged {m}"),
        MatchPattern::Tagged(m, Some(q)) => format!("tagged {m} {}", pattern(q)),
        MatchPattern::List(v) => {
            let items: Vec<String> = v.iter().map(|(n, q)| match n {
                Some(n) => format!("{n}: {}", pattern(q)),
                None => pattern(q),
            }).collect();
            format!("'{{{}}}", items.join(", "))
        }
    }
}

/// The parts of a condition with patterns, `&&&` between them.
fn cond_parts(c: &[CondPart]) -> String {
    let v: Vec<String> = c.iter().map(|p| match p {
        CondPart::Expr(e) => expr(e),
        CondPart::Matches(e, q) => format!("{} matches {}", expr(e), pattern(q)),
    }).collect();
    v.join(" &&& ")
}

/// An expression (binary, unary and conditional ones in parentheses).
pub fn expr(e: &Expr) -> String {
    match &e.kind {
        ExprKind::Num(n) => number(n),
        ExprKind::Real(r) => format!("{r:?}"),
        ExprKind::Str(s) => format!("{s:?}"),
        ExprKind::Ident(n) => n.clone(),
        ExprKind::Matched(n) => format!("{n}.matched"),
        ExprKind::Hier(p) => p.join("."),
        ExprKind::Index(a, i) => format!("{}[{}]", expr(a), expr(i)),
        ExprKind::Range(a, m, l) => format!("{}[{}:{}]", expr(a), expr(m), expr(l)),
        ExprKind::IndexedRange(a, b, w, up) => {
            format!("{}[{} {}: {}]", expr(a), expr(b), if *up { "+" } else { "-" }, expr(w))
        }
        ExprKind::Unary(op, a) => format!("({}{})", unop(*op), expr(a)),
        ExprKind::Binary(op, a, b) => format!("({} {} {})", expr(a), binop(*op), expr(b)),
        ExprKind::Cond(c, a, b) => format!("({} ? {} : {})", expr(c), expr(a), expr(b)),
        ExprKind::Concat(es) => format!("{{{}}}", list(es)),
        ExprKind::Repl(n, es) => format!("{{{}{{{}}}}}", expr(n), list(es)),
        ExprKind::Call(n, args) => format!("{n}({})", list(args)),
        ExprKind::SysCall(n, args) => format!("{n}({})", list(args)),
        ExprKind::SizeCast { width, sign, e } => {
            let c = format!("{}'({})", expr(width), expr(e));
            match sign {
                CastSign::Operand => c,
                CastSign::Signed => format!("signed'({c})"),
                CastSign::Unsigned => format!("unsigned'({c})"),
            }
        }
        ExprKind::DelayList { delays, .. } => format!("({})", list(delays)),
        ExprKind::Type(t) => format!("type({})", data_type(t)),
        ExprKind::Cast(t, x) => format!("{}'({})", data_type(t), expr(x)),
        ExprKind::Member(a, m) => format!("{}.{m}", expr(a)),
        ExprKind::Tagged(m, None) => format!("tagged {m}"),
        ExprKind::Tagged(m, Some(v)) => format!("tagged {m} ({})", expr(v)),
        ExprKind::TagIs(a, m) => format!("$tag_is({}, {m})", expr(a)),
        ExprKind::Unchecked(a) => format!("$unchecked({})", expr(a)),
        ExprKind::CondMatches(c, a, b) => format!("({} ? {} : {})", cond_parts(c), expr(a), expr(b)),
        ExprKind::NewArray(n, init) => match init {
            Some(i) => format!("new[{}]({})", expr(n), expr(i)),
            None => format!("new[{}]", expr(n)),
        },
        ExprKind::Last => "$".into(),
        ExprKind::AssignExpr { lhs, rhs } => format!("({} = {})", expr(lhs), expr(rhs)),
        ExprKind::IncDec { prefix, inc, e } => {
            let op = if *inc { "++" } else { "--" };
            if *prefix { format!("({op}{})", expr(e)) } else { format!("({}{op})", expr(e)) }
        }
        ExprKind::Stream { left, slice, items } => {
            let s = slice.as_ref().map(|s| expr(s)).unwrap_or_default();
            format!("{{{}{s}{{{}}}}}", if *left { "<<" } else { ">>" }, list(items))
        }
        ExprKind::ClassMember { class, name } => format!("{}::{name}", class_ref(class)),
        ExprKind::Null => "null".into(),
        ExprKind::EmptyArg => String::new(),
        ExprKind::NamedArg(n, e) => format!(".{n}({})", expr(e)),
        ExprKind::New(args) => format!("new({})", list(args)),
        ExprKind::NewTyped(c, args) => format!("{}::new({})", class_ref(c), list(args)),
        ExprKind::NewCopy(x) => format!("new {}", expr(x)),
        ExprKind::MethodCall(o, m, args) => format!("{}.{m}({})", expr(o), list(args)),
        ExprKind::Randomize { obj, vars, with, std, only } => {
            let f = match (obj, std) {
                (Some(o), _) => format!("{}.randomize", expr(o)),
                (None, true) => "std::randomize".to_string(),
                (None, false) => "this.randomize".to_string(),
            };
            let l = only.as_ref().map(|l| format!(" ({})", l.join(", "))).unwrap_or_default();
            let w = with.as_ref().map(|v| format!(" with{l} {{ {}}}", citems(v))).unwrap_or_default();
            format!("{f}({}){w}", list(vars))
        }
        ExprKind::ArrayWith { arr, method, depth, with } => format!("{}.{method}($it{depth}) with ({})", expr(arr), expr(with)),
        ExprKind::StaticCall(c, m, args) => format!("{}::{m}({})", class_ref(c), list(args)),
        ExprKind::Pattern(t, items) => {
            let items: Vec<String> = items
                .iter()
                .map(|it| match it {
                    PatItem::Pos(v) => expr(v),
                    PatItem::Key(k, v) => format!("{k}: {}", expr(v)),
                    PatItem::Index(k, v) => format!("{}: {}", expr(k), expr(v)),
                    PatItem::Default(v) => format!("default: {}", expr(v)),
                    PatItem::Type(t, v) => format!("type({}): {}", data_type(t), expr(v)),
                    PatItem::Repl(n, v) => format!("{}{{{}}}", expr(n), list(v)),
                })
                .collect();
            let t = t.as_ref().map(|t| format!("type({})", data_type(t))).unwrap_or_default();
            format!("{t}'{{{}}}", items.join(", "))
        }
    }
}

/// `[msb:lsb]`.
fn range(r: &Range) -> String {
    format!("[{}:{}]", expr(&r.0), expr(&r.1))
}

/// Ranges one after another.
fn ranges(rs: &[Range]) -> String {
    rs.iter().map(range).collect()
}

/// A data type as written (`ast::DataType`).
pub fn data_type(t: &DataType) -> String {
    let mut s = match &t.kind {
        TypeKind::Implicit => "implicit".to_string(),
        TypeKind::Int(k) => format!("{k:?}").to_lowercase(),
        TypeKind::Real(k) => format!("{k:?}").to_lowercase(),
        TypeKind::String => "string".into(),
        TypeKind::Chandle => "chandle".into(),
        TypeKind::Event => "event".into(),
        TypeKind::Void => "void".into(),
        TypeKind::Struct(st) => {
            let mut s = String::from(if st.tagged { "union tagged" } else if st.union { "union" } else { "struct" });
            if st.packed {
                s.push_str(" packed");
            }
            s.push_str(" {");
            for m in &st.members {
                let heap: String = m.heap.iter().map(heap_dim).collect();
                let _ = write!(s, " {} {}{}{heap}", data_type(&m.ty), m.name, ranges(&m.dims));
                if let Some(d) = &m.default {
                    let _ = write!(s, " = {}", expr(d));
                }
                s.push(';');
            }
            s.push_str(" }");
            s
        }
        TypeKind::Enum(et) => {
            let base = et.base.as_ref().map(|b| format!(" {}", data_type(b))).unwrap_or_default();
            let items: Vec<String> = et
                .items
                .iter()
                .map(|i| match &i.value {
                    Some(v) => format!("{} = {}", i.name, expr(v)),
                    None => i.name.clone(),
                })
                .collect();
            format!("enum{base} {{{}}}", items.join(", "))
        }
        TypeKind::Named { scope: Some(p), name } => format!("{p}::{name}"),
        TypeKind::Named { scope: None, name } => name.clone(),
        TypeKind::SpecMember { class, name } => format!("{}::{name}", class_ref(class)),
        TypeKind::Spec { scope, name, args } => {
            format!("{}{name} #({})", scope.as_ref().map(|p| format!("{p}::")).unwrap_or_default(), args.iter().map(conn).collect::<Vec<_>>().join(", "))
        }
        TypeKind::VirtualInterface(n) => format!("virtual {n}"),
        TypeKind::IfaceMember { port, name } => format!("{port}.{name}"),
        TypeKind::TypeOf(e) => format!("type({})", expr(e)),
    };
    match t.signed {
        Some(true) => s.push_str(" signed"),
        Some(false) => s.push_str(" unsigned"),
        None => {}
    }
    s.push_str(&ranges(&t.packed));
    s
}

/// A queue, dynamic or associative dimension.
fn heap_dim(h: &HeapKind) -> String {
    match h {
        HeapKind::Dynamic => "[]".into(),
        HeapKind::Queue(None) => "[$]".into(),
        HeapKind::Queue(Some(m)) => format!("[$:{}]", expr(m)),
        HeapKind::Assoc(None) => "[*]".into(),
        HeapKind::Assoc(Some(k)) => format!("[{}]", data_type(k)),
    }
}

/// A typedef as written.
fn typedef_text(t: &Typedef) -> String {
    let heap: String = t.heap.iter().map(heap_dim).collect();
    format!("typedef {} {}{}{heap};", data_type(&t.ty), t.name, ranges(&t.dims))
}

/// A drive strength ` (strength s0, s1)` (empty for none).
fn strength(s: Option<(u8, u8)>) -> String {
    match s {
        Some((a, b)) => format!(" (strength {a}, {b})"),
        None => String::new(),
    }
}

/// A delay ` #(d)` (empty for none).
fn delay(d: Option<&Expr>) -> String {
    match d {
        Some(d @ Expr { kind: ExprKind::DelayList { .. }, .. }) => format!(" #{}", expr(d)),
        Some(d) => format!(" #({})", expr(d)),
        None => String::new(),
    }
}

/// A class as an expression names it, with its parameter values.
fn class_ref(c: &ClassRef) -> String {
    let mut s = match &c.args {
        None => c.name.clone(),
        Some(a) => format!("{} #({})", c.name, a.iter().map(conn).collect::<Vec<_>>().join(", ")),
    };
    c.path.iter().for_each(|p| s += &format!("::{p}"));
    s
}

/// A port connection or parameter value.
fn conn(c: &Conn) -> String {
    match c {
        Conn::Positional(e) => e.as_ref().map(expr).unwrap_or_default(),
        Conn::Named(n, e) => format!(".{n}({})", e.as_ref().map(expr).unwrap_or_default()),
        Conn::Wildcard => ".*".into(),
    }
}

/// An event control.
pub fn event_ctl(ec: &EventCtl) -> String {
    match ec {
        EventCtl::Star => "@*".into(),
        EventCtl::List(l) => {
            let parts: Vec<String> = l
                .iter()
                .map(|(edge, e)| {
                    let k = match edge {
                        Edge::Any => "",
                        Edge::Pos => "posedge ",
                        Edge::Neg => "negedge ",
                    };
                    format!("{k}{}", expr(e))
                })
                .collect();
            format!("@({})", parts.join(" or "))
        }
    }
}

/// A cycle count or range.
fn cycles(c: &Cycles) -> String {
    match (&c.hi, c.unbounded) {
        (_, true) => format!("[{}:$]", expr(&c.lo)),
        (Some(h), false) => format!("[{}:{}]", expr(&c.lo), expr(h)),
        (None, false) => expr(&c.lo),
    }
}

/// A sequence.
fn sequence(s: &Sequence) -> String {
    let rep = |c: &Cycles| match (&c.hi, c.unbounded) {
        (None, false) => format!("[{}]", expr(&c.lo)),
        _ => cycles(c),
    };
    match s {
        Sequence::Bool(e) => expr(e),
        Sequence::Delay(a, c, b) => {
            let d = match (&c.hi, c.unbounded) {
                (None, false) => format!("##{}", expr(&c.lo)),
                _ => format!("##{}", cycles(c)),
            };
            match a {
                Some(a) => format!("({} {d} {})", sequence(a), sequence(b)),
                None => format!("({d} {})", sequence(b)),
            }
        }
        Sequence::Repeat(a, c) => format!("{}[*{}]", sequence(a), rep(c).trim_start_matches('[').trim_end_matches(']')),
        Sequence::Goto(e, c) => format!("{}[->{}]", expr(e), rep(c).trim_start_matches('[').trim_end_matches(']')),
        Sequence::NonCons(e, c) => format!("{}[={}]", expr(e), rep(c).trim_start_matches('[').trim_end_matches(']')),
        Sequence::Or(a, b) => format!("({} or {})", sequence(a), sequence(b)),
        Sequence::And(a, b) => format!("({} and {})", sequence(a), sequence(b)),
        Sequence::Intersect(a, b) => format!("({} intersect {})", sequence(a), sequence(b)),
        Sequence::Throughout(e, b) => format!("({} throughout {})", expr(e), sequence(b)),
        Sequence::Within(a, b) => format!("({} within {})", sequence(a), sequence(b)),
        Sequence::Clocked(ev, a) => format!("(@({}) {})", event_ctl(ev), sequence(a)),
        Sequence::Match(a, items) => {
            let items: Vec<String> = items.iter().map(match_item).collect();
            format!("({}, {})", sequence(a), items.join(", "))
        }
        Sequence::Init(v, a) => format!("(init {} {})", inits(v), sequence(a)),
        Sequence::FirstMatch(a) => format!("first_match({})", sequence(a)),
    }
}

/// A property.
fn property(p: &Property) -> String {
    match p {
        Property::Seq(s) => sequence(s),
        Property::Not(a) => format!("not {}", property(a)),
        Property::And(a, b) => format!("({} and {})", property(a), property(b)),
        Property::Or(a, b) => format!("({} or {})", property(a), property(b)),
        Property::Implies { ante, next, cons } => format!("({} {} {})", sequence(ante), if *next { "|=>" } else { "|->" }, property(cons)),
        Property::If(c, a, b) => match b {
            Some(b) => format!("(if ({}) {} else {})", expr(c), property(a), property(b)),
            None => format!("(if ({}) {})", expr(c), property(a)),
        },
        Property::Clocked(ev, a) => format!("(@({}) {})", event_ctl(ev), property(a)),
        Property::Init(v, a) => format!("(init {} {})", inits(v), property(a)),
        Property::Strong(a) => format!("strong({})", sequence(a)),
        Property::Abort { accept, sync, cond, prop } => {
            let op = format!("{}{}_on", if *sync { "sync_" } else { "" }, if *accept { "accept" } else { "reject" });
            format!("({op} ({}) {})", expr(cond), property(prop))
        }
    }
}

/// A match item.
fn match_item(m: &SeqItem) -> String {
    match m {
        SeqItem::Assign(n, e) => format!("{n} = {}", expr(e)),
        SeqItem::Call(s) => match &**s {
            Stmt::SysTask { name, .. } | Stmt::TaskCall { name, .. } => format!("{name}(..)"),
            Stmt::Discard { e, .. } => expr(e),
            _ => "call".into(),
        },
    }
}

/// The initializers of local variables.
fn inits(v: &[(String, Expr)]) -> String {
    let v: Vec<String> = v.iter().map(|(n, e)| format!("{n} = {}", expr(e))).collect();
    format!("{{{}}}", v.join(", "))
}

/// A delay or event control.
fn timing(t: &Timing) -> String {
    match t {
        Timing::Delay(d) => format!("#({})", expr(d)),
        Timing::Event(ec) => event_ctl(ec),
        Timing::Repeat(n, ec) => format!("repeat ({}) {}", expr(n), event_ctl(ec)),
        Timing::Cycle(n) => format!("##({})", expr(n)),
    }
}

/// A blocking assignment without timing as `lhs = rhs` (for a `for` header).
fn simple_assign(s: &Stmt) -> Option<String> {
    match s {
        Stmt::Assign { lhs, rhs, nonblocking: false, timing: None, .. } => Some(format!("{} = {}", expr(lhs), expr(rhs))),
        _ => None,
    }
}

/// ` : name` of a named block (empty for none).
fn name(n: Option<&str>) -> String {
    match n {
        Some(n) => format!(" : {n}"),
        None => String::new(),
    }
}

impl Printer {
    /// Append a line at the current indentation.
    fn line(&mut self, s: impl AsRef<str>) {
        for _ in 0..self.ind {
            self.out.push_str("  ");
        }
        self.out.push_str(s.as_ref());
        self.out.push('\n');
    }

    /// Print a module.
    fn module(&mut self, m: &Module) {
        let kind = if m.udp.is_some() {
            "primitive"
        } else if m.package {
            "package"
        } else if m.interface {
            "interface"
        } else if m.program {
            "program"
        } else {
            "module"
        };
        self.line(format!("{kind} {} ({});", m.name, m.ports.join(", ")));
        self.ind += 1;
        if let Some((u, p)) = m.timescale {
            self.line(format!("// timescale 1e{u} / 1e{p}"));
        }
        if let Some(n) = &m.default_nettype {
            self.line(format!("// default_nettype {n}"));
        }
        if let Some(d) = m.unconnected_drive {
            self.line(format!("// unconnected_drive pull{}", d as u8));
        }
        let list = |v: &[crate::ast::Import]| v.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(", ");
        if !m.imports.is_empty() {
            self.line(format!("// imports {}", list(&m.imports)));
        }
        if !m.unit_imports.is_empty() {
            self.line(format!("// file scope imports {}", list(&m.unit_imports)));
        }
        if !m.exports.is_empty() {
            self.line(format!("// exports {}", list(&m.exports)));
        }
        for (p, i, r, mp) in &m.iface_ports {
            let r = r.as_ref().map(range).unwrap_or_default();
            let mp = mp.as_ref().map(|m| format!(".{m}")).unwrap_or_default();
            self.line(format!("// interface port {i}{mp} {p}{r}"));
        }
        if !m.modports.is_empty() {
            self.line(format!("// modports {}", m.modports.join(", ")));
        }
        if !m.keyword_names.is_empty() {
            // each name once, where it first appears (what the lint reports)
            let mut names: Vec<&str> = Vec::new();
            for (n, _) in &m.keyword_names {
                if !names.contains(&n.as_str()) {
                    names.push(n);
                }
            }
            self.line(format!("// keyword names {}", names.join(", ")));
        }
        if let Some(u) = &m.udp {
            if let Some(i) = &u.init {
                self.line(format!("initial {};", expr(i)));
            }
            self.line(if u.sequential { "table // sequential" } else { "table" });
            for (ins, cur, out) in &u.rows {
                let cur = cur.as_ref().map(|c| format!(" : {c}")).unwrap_or_default();
                self.line(format!("  {}{cur} : {out};", ins.join(" ")));
            }
            self.line("endtable");
        }
        self.items(&m.items);
        for n in &m.nested {
            self.module(n);
        }
        self.ind -= 1;
        self.line(format!("end{kind}"));
    }

    /// Print items.
    fn items(&mut self, items: &[Item]) {
        for it in items {
            self.item(it);
        }
    }

    /// A declaration.
    fn decl_text(d: &Decl) -> String {
        let mut s = String::new();
        if d.static_ {
            s.push_str("static ");
        }
        if d.automatic {
            s.push_str("automatic ");
        }
        if let Some(dir) = d.dir {
            s.push_str(match dir {
                Dir::Input => "input ",
                Dir::Output => "output ",
                Dir::Inout => "inout ",
            });
        }
        if d.genvar {
            s.push_str("genvar");
        } else if d.is_net {
            s.push_str(&format!("{:?}", d.net).to_lowercase());
        } else {
            s.push_str("var");
        }
        if !d.explicit_kind {
            s.push_str("(implicit)");
        }
        if d.real_net {
            s.push_str(" real");
        }
        s.push_str(&strength(d.strength));
        s.push_str(&delay(d.delay.as_ref()));
        // (no type keyword: only signing and packed dimensions, or nothing)
        let t = data_type(&d.ty);
        let t = t.strip_prefix("implicit").map(str::trim_start).unwrap_or(&t);
        if !d.genvar && !t.is_empty() {
            let _ = write!(s, " {t}");
        }
        let names: Vec<String> = d
            .names
            .iter()
            .map(|n| {
                let init = n.init.as_ref().map(|i| format!(" = {}", expr(i))).unwrap_or_default();
                let heap = match &n.heap {
                    None => String::new(),
                    Some(HeapKind::Dynamic) => "[]".into(),
                    Some(HeapKind::Queue(None)) => "[$]".into(),
                    Some(HeapKind::Queue(Some(m))) => format!("[$:{}]", expr(m)),
                Some(HeapKind::Assoc(None)) => "[*]".into(),
                Some(HeapKind::Assoc(Some(k))) => format!("[{}]", data_type(k)),
                };
                format!("{}{}{heap}{init}", n.name, ranges(&n.dims))
            })
            .collect();
        let _ = write!(s, " {};", names.join(", "));
        s
    }

    /// Print an item.
    fn item(&mut self, it: &Item) {
        match it {
            Item::Decl(d) => self.line(Self::decl_text(d)),
            Item::Param(p) => self.line(Self::param_text(p)),
            Item::Typedef(t) => self.line(typedef_text(t)),
            Item::TypeParam { local, name, default, .. } => {
                let kw = if *local { "localparam" } else { "parameter" };
                let d = default.as_ref().map(|t| format!(" = {}", data_type(t))).unwrap_or_default();
                self.line(format!("{kw} type {name}{d};"));
            }
            Item::SpecPath { srcs, dsts, delay, .. } => {
                self.line(format!("specify ({} => {}) = {};", srcs.join(", "), dsts.join(", "), expr(delay)))
            }
            Item::Defparam { target, value, .. } => {
                self.line(format!("defparam {} = {};", target.join("."), expr(value)))
            }
            Item::ContAssign { delay: d, lhs, rhs, strength: st, .. } => {
                self.line(format!("assign{}{} {} = {};", strength(*st), delay(d.as_ref()), expr(lhs), expr(rhs)))
            }
            Item::Process { kind, body, .. } => {
                let k = match kind {
                    ProcKind::Initial => "initial",
                    ProcKind::Always => "always",
                    ProcKind::AlwaysComb => "always_comb",
                    ProcKind::AlwaysFf => "always_ff",
                    ProcKind::AlwaysLatch => "always_latch",
                    ProcKind::Final => "final",
                };
                self.stmt_prefixed(k, body);
            }
            Item::Instances { module, params, insts, .. } => {
                let ps = if params.is_empty() {
                    String::new()
                } else {
                    format!(" #({})", params.iter().map(conn).collect::<Vec<_>>().join(", "))
                };
                for i in insts {
                    let cs: Vec<String> = i.conns.iter().map(conn).collect();
                    self.line(format!("{module}{ps} {}{}({});", i.name, ranges(&i.dims), cs.join(", ")));
                }
            }
            Item::Subroutine(f) => self.subroutine(f),
            Item::DpiExport(e) => {
                let kw = if e.is_task { "task" } else { "function" };
                self.line(format!("export \"{}\" = {kw} {};", e.c_name, e.name));
            }
            Item::Clocking(c) => {
                let skew = |s: &ClockSkew| match s {
                    ClockSkew::Step => "1step".to_string(),
                    ClockSkew::Delay(d) => format!("#({})", expr(d)),
                };
                let kw = if c.default { "default clocking" } else { "clocking" };
                self.line(format!("{kw} {} {};", c.name, event_ctl(&c.event)));
                for s in &c.signals {
                    let (dir, sk) = match s.dir {
                        Dir::Input => ("input", format!("input {}", skew(&s.input))),
                        Dir::Output => ("output", format!("output {}", skew(&s.output))),
                        Dir::Inout => ("inout", format!("input {} output {}", skew(&s.input), skew(&s.output))),
                    };
                    self.line(format!("  {dir} [{sk}] {} = {};", s.name, expr(&s.signal)));
                }
                self.line("endclocking")
            }
            Item::Attributes { attrs, .. } => {
                let a: Vec<String> = attrs.iter().map(|(n, v)| v.as_ref().map_or(n.clone(), |v| format!("{n} = {}", expr(v)))).collect();
                self.line(format!("(* {} *)", a.join(", ")))
            }
            Item::ElabTask { name, args, .. } => {
                let a: Vec<String> = args.iter().map(|a| a.as_ref().map(expr).unwrap_or_default()).collect();
                self.line(format!("{name}({});", a.join(", ")))
            }
            Item::Assert(a) => self.conc_assert(a),
            Item::SpecUse(u) => self.line(format!("// uses {}", class_ref(&u.class))),
            Item::Class(c) => {
                let mut head = format!("{}class {}", if c.abstract_ { "virtual " } else { "" }, c.name);
                if let Some(b) = &c.base {
                    let _ = write!(head, " extends {b}");
                    if let Some(ps) = &c.base_params {
                        let _ = write!(head, " #({})", ps.iter().map(conn).collect::<Vec<_>>().join(", "));
                    }
                    if let Some(a) = &c.base_args {
                        let _ = write!(head, "({})", list(a));
                    }
                }
                if !c.interfaces.is_empty() {
                    let v: Vec<String> = c.interfaces.iter().map(|(n, ps)| match ps {
                        Some(ps) => format!("{n} #({})", ps.iter().map(conn).collect::<Vec<_>>().join(", ")),
                        None => n.clone(),
                    }).collect();
                    let _ = write!(head, " implements {}", v.join(", "));
                }
                self.line(format!("{head};"));
                self.ind += 1;
                for p in &c.params {
                    self.line("// parameter port");
                    self.item(p);
                }
                for s in &c.spec_uses {
                    self.line(format!("// uses {}", class_ref(&s.class)));
                }
                for p in c.consts.iter().filter_map(LocalConst::param) {
                    self.line(Self::param_text(p));
                }
                for t in &c.typedefs {
                    self.line(typedef_text(t));
                }
                for d in &c.props {
                    self.line(Self::decl_text(d));
                }
                for d in &c.static_props {
                    self.line("// static");
                    self.item(d);
                }
                for k in &c.classes {
                    self.item(k);
                }
                for (r, cyclic) in &c.rand {
                    self.line(format!("// {} {r}", if *cyclic { "randc" } else { "rand" }));
                }
                for k in &c.constraints {
                    self.line(format!("{}constraint {} {{ {}}}", if k.static_ { "static " } else { "" }, k.name, citems(&k.items)));
                }
                for f in &c.methods {
                    if c.virtuals.contains(&f.name) {
                        self.line("// virtual");
                    }
                    if c.statics.contains(&f.name) {
                        self.line("// static");
                    }
                    self.subroutine(f);
                }
                self.ind -= 1;
                self.line("endclass");
            }
            Item::GenFor { init_var, init, cond, step_var, step, name: n, items, .. } => {
                self.line(format!(
                    "for ({init_var} = {}; {}; {step_var} = {}) begin{}",
                    expr(init),
                    expr(cond),
                    expr(step),
                    name(n.as_deref())
                ));
                self.gen_items(items);
            }
            Item::GenIf { cond, then_items, then_name, else_items, else_name, .. } => {
                self.line(format!("if ({}) begin{}", expr(cond), name(then_name.as_deref())));
                self.gen_items(then_items);
                if !else_items.is_empty() || else_name.is_some() {
                    self.line(format!("else begin{}", name(else_name.as_deref())));
                    self.gen_items(else_items);
                }
            }
            Item::GenCase { expr: e, arms, .. } => {
                self.line(format!("case ({})", expr(e)));
                self.ind += 1;
                for (labels, n, items) in arms {
                    let l = if labels.is_empty() { "default".to_string() } else { list(labels) };
                    self.line(format!("{l}: begin{}", name(n.as_deref())));
                    self.gen_items(items);
                }
                self.ind -= 1;
                self.line("endcase");
            }
            Item::GenBlock { name: n, items, .. } => {
                self.line(format!("begin{}", name(n.as_deref())));
                self.gen_items(items);
            }
            Item::Gate { kind, inst_name, dims, terms, strength: st, delay: d, .. } => {
                let n = inst_name.clone().unwrap_or_default();
                let r = dims.as_ref().map(range).unwrap_or_default();
                self.line(format!("{kind}{}{} {n}{r}({});", strength(*st), delay(d.as_ref()), list(terms)));
            }
        }
    }

    /// Print the items of a generate block (indented).
    fn gen_items(&mut self, items: &[Item]) {
        self.ind += 1;
        self.items(items);
        self.ind -= 1;
        self.line("end");
    }

    /// A parameter declaration.
    fn param_text(p: &ParamDecl) -> String {
        let kw = if p.local { "localparam" } else { "parameter" };
        let mut s = kw.to_string();
        match &p.ty {
            Some(t) => _ = write!(s, " {}", data_type(t)),
            None if p.signed => s.push_str(" signed"),
            None => {}
        }
        let dims = ranges(&p.unpacked);
        match &p.value {
            Some(v) => _ = write!(s, " {}{dims} = {};", p.name, expr(v)),
            None => _ = write!(s, " {}{dims};", p.name),
        }
        s
    }

    /// Print a function or task.
    fn subroutine(&mut self, f: &SubroutineDecl) {
        let auto = if f.automatic { " automatic" } else { "" };
        if f.is_task {
            self.line(format!("task{auto} {};", f.name));
        } else {
            let ret = f.ret.as_ref().map_or("void".to_string(), data_type);
            self.line(format!("function{auto} {ret} {};", f.name));
        }
        self.ind += 1;
        for p in f.params.iter().filter_map(LocalConst::param) {
            self.line(Self::param_text(p));
        }
        for t in &f.typedefs {
            self.line(typedef_text(t));
        }
        for d in &f.decls {
            self.line(Self::decl_text(d));
        }
        self.stmt(&f.body);
        self.ind -= 1;
        self.line(if f.is_task { "endtask" } else { "endfunction" });
    }

    /// `prefix` followed by the statement (on the same line for a block).
    fn stmt_prefixed(&mut self, prefix: &str, s: &Stmt) {
        match s {
            Stmt::Block { .. } => {
                let start = self.out.len();
                self.stmt(s);
                // put the prefix in front of the block's first line
                let first = &self.out[start..];
                let indent = first.len() - first.trim_start().len();
                self.out.insert_str(start + indent, &format!("{prefix} "));
            }
            _ => {
                self.line(prefix);
                self.ind += 1;
                self.stmt(s);
                self.ind -= 1;
            }
        }
    }

    /// Print a concurrent assertion.
    fn conc_assert(&mut self, a: &ConcAssert) {
        let kind = match a.kind {
            AssertKind::Assert => "assert property",
            AssertKind::Assume => "assume property",
            AssertKind::Cover => "cover property",
            AssertKind::CoverSeq => "cover sequence",
        };
        let label = a.label.as_ref().map(|l| format!("{l}: ")).unwrap_or_default();
        let dis = a.disable.as_ref().map(|d| format!("disable iff ({}) ", expr(d))).unwrap_or_default();
        let end = a.endpoint.as_ref().map(|n| format!(" // end points: {n}")).unwrap_or_default();
        self.line(format!("{label}{kind} ({} {dis}{}){end}", event_ctl(&a.clock), property(&a.prop)));
        self.ind += 1;
        self.stmt(&a.pass);
        self.line("else");
        self.stmt(&a.fail);
        self.ind -= 1;
    }

    /// Print a statement.
    fn stmt(&mut self, s: &Stmt) {
        match s {
            Stmt::Null => self.line(";"),
            Stmt::ProcAssert(a) => self.conc_assert(a),
            Stmt::AssertFlush => self.line("// flush procedural assertions"),
            Stmt::Block { name: n, decls, imports, params, typedefs, stmts, fork } => {
                let (open, close) = match fork {
                    None => ("begin", "end"),
                    Some(Join::All) => ("fork", "join"),
                    Some(Join::Any) => ("fork", "join_any"),
                    Some(Join::None) => ("fork", "join_none"),
                };
                self.line(format!("{open}{}", name(n.as_deref())));
                self.ind += 1;
                for i in imports {
                    self.line(format!("import {i};"));
                }
                for p in params.iter().filter_map(LocalConst::param) {
                    self.line(Self::param_text(p));
                }
                for t in typedefs {
                    self.line(typedef_text(t));
                }
                for d in decls {
                    self.line(Self::decl_text(d));
                }
                for s in stmts {
                    self.stmt(s);
                }
                self.ind -= 1;
                self.line(close);
            }
            Stmt::Assign { lhs, rhs, nonblocking, timing: t, .. } => {
                let op = if *nonblocking { "<=" } else { "=" };
                let t = t.as_ref().map(|t| format!("{} ", timing(t))).unwrap_or_default();
                self.line(format!("{} {op} {t}{};", expr(lhs), expr(rhs)));
            }
            Stmt::If { cond, then_s, else_s, .. } => {
                self.stmt_prefixed(&format!("if ({})", expr(cond)), then_s);
                if let Some(e) = else_s {
                    self.stmt_prefixed("else", e);
                }
            }
            Stmt::IfMatches { cond, then_s, else_s, .. } => {
                self.stmt_prefixed(&format!("if ({})", cond_parts(cond)), then_s);
                if let Some(e) = else_s {
                    self.stmt_prefixed("else", e);
                }
            }
            Stmt::CaseMatches { kind, unique, expr: e, items, default, .. } => {
                let k = match kind {
                    CaseKind::Case => "case",
                    CaseKind::CaseZ => "casez",
                    CaseKind::CaseX => "casex",
                };
                self.line(format!("{}{k} ({}) matches", if *unique { "priority " } else { "" }, expr(e)));
                self.ind += 1;
                for it in items {
                    let g = it.guard.as_ref().map_or(String::new(), |g| format!(" &&& {}", expr(g)));
                    self.stmt_prefixed(&format!("{}{g}:", pattern(&it.pattern)), &it.body);
                }
                if let Some(d) = default {
                    self.stmt_prefixed("default:", d);
                }
                self.ind -= 1;
                self.line("endcase");
            }
            Stmt::Case { kind, expr: e, arms, default, .. } => {
                let k = match kind {
                    CaseKind::Case => "case",
                    CaseKind::CaseZ => "casez",
                    CaseKind::CaseX => "casex",
                };
                self.line(format!("{k} ({})", expr(e)));
                self.ind += 1;
                for (labels, body) in arms {
                    self.stmt_prefixed(&format!("{}:", list(labels)), body);
                }
                if let Some(d) = default {
                    self.stmt_prefixed("default:", d);
                }
                self.ind -= 1;
                self.line("endcase");
            }
            Stmt::For { init, cond, step, body, .. } if simple_assign(init).is_some() && simple_assign(step).is_some() => {
                let head = format!(
                    "for ({}; {}; {})",
                    simple_assign(init).unwrap(),
                    expr(cond),
                    simple_assign(step).unwrap()
                );
                self.stmt_prefixed(&head, body);
            }
            Stmt::For { init, cond, step, body, .. } => {
                self.line("for");
                self.ind += 1;
                self.stmt_prefixed("init:", init);
                self.line(format!("cond: {}", expr(cond)));
                self.stmt_prefixed("step:", step);
                self.ind -= 1;
                self.stmt_prefixed("do", body);
            }
            Stmt::While { cond, body, .. } => self.stmt_prefixed(&format!("while ({})", expr(cond)), body),
            Stmt::DoWhile { cond, body, .. } => {
                self.stmt_prefixed("do", body);
                self.line(format!("while ({});", expr(cond)));
            }
            Stmt::Repeat { count, body, .. } => self.stmt_prefixed(&format!("repeat ({})", expr(count)), body),
            Stmt::Forever { body, .. } => self.stmt_prefixed("forever", body),
            Stmt::Foreach { array, vars, body, .. } => {
                let v: Vec<String> = vars.iter().map(|v| v.clone().unwrap_or_default()).collect();
                self.stmt_prefixed(&format!("foreach ({}[{}])", expr(array), v.join(", ")), body)
            }
            Stmt::Timed { timing: t, body, .. } => self.stmt_prefixed(&timing(t), body),
            Stmt::Wait { cond, body, .. } => self.stmt_prefixed(&format!("wait ({})", expr(cond)), body),
            Stmt::Exported { forkjoin } => self.line(format!("extern{};", if *forkjoin { " forkjoin" } else { "" })),
            Stmt::Foreign(f) => {
                let p: Vec<String> = f.ports.iter().map(|p| format!("{:?} {}{}", p.dir, p.name, if p.unpacked { "[]" } else { "" })).collect();
                let q = if f.pure { "pure " } else if f.context { "context " } else { "" };
                self.line(format!("foreign {q}\"{}\"({});", f.c_name, p.join(", ")));
            }
            Stmt::SysTask { name: n, args, .. } => {
                let a: Vec<String> = args.iter().map(|a| a.as_ref().map(expr).unwrap_or_default()).collect();
                self.line(format!("{n}({});", a.join(", ")));
            }
            Stmt::TaskCall { name: n, args, .. } => self.line(format!("{n}({});", list(args))),
            Stmt::MethodCall { obj, name: n, args, .. } => self.line(format!("{}.{n}({});", expr(obj), list(args))),
            Stmt::StaticCall { class, name: n, args, .. } => self.line(format!("{}::{n}({});", class_ref(class), list(args))),
            Stmt::Disable { name: n, .. } => self.line(format!("disable {n};")),
            Stmt::Force { lhs, rhs: Some(r), .. } => self.line(format!("force {} = {};", expr(lhs), expr(r))),
            Stmt::Force { lhs, rhs: None, .. } => self.line(format!("release {};", expr(lhs))),
            Stmt::Trigger { target, nonblocking, .. } => self.line(format!("{} {};", if *nonblocking { "->>" } else { "->" }, expr(target))),
            Stmt::Return { value, .. } => match value {
                Some(v) => self.line(format!("return {};", expr(v))),
                None => self.line("return;"),
            },
            Stmt::Break { .. } => self.line("break;"),
            Stmt::Continue { .. } => self.line("continue;"),
            Stmt::Discard { e: e @ Expr { kind: ExprKind::ArrayWith { .. }, .. }, .. } => self.line(format!("{};", expr(e))),
            Stmt::Discard { e, .. } => self.line(format!("void'({});", expr(e))),
            Stmt::WaitFork { .. } => self.line("wait fork;"),
            Stmt::NoMatch { case, .. } => self.line(format!("/* no branch of a unique or priority {} taken */;", if *case { "case" } else { "if" })),
            Stmt::Deferred { final_, cover, cond, pass, fail, .. } => {
                let kw = if *cover { "cover" } else { "assert" };
                self.line(format!("{kw} {} ({})", if *final_ { "final" } else { "#0" }, expr(cond)));
                self.ind += 1;
                self.stmt(pass);
                self.line("else");
                self.stmt(fail);
                self.ind -= 1;
            }
        }
    }
}
