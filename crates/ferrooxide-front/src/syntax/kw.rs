//! Keywords of IEEE 1364-2005 and IEEE 1800-2017 (Annex B).
//!
//! A keyword is "hard" when no name may be spelled like it. For now (until keyword sets per
//! dialect, `begin_keywords`) these are the words the old parser refused as names; every other
//! keyword is "soft": the parser accepts it as a name where only a name can stand.
// generated from the keyword lists of both standards; keep sorted

/// A keyword.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kw {
    /// `accept_on`
    AcceptOn,
    /// `alias`
    Alias,
    /// `always`
    Always,
    /// `always_comb`
    AlwaysComb,
    /// `always_ff`
    AlwaysFf,
    /// `always_latch`
    AlwaysLatch,
    /// `and`
    And,
    /// `assert`
    Assert,
    /// `assign`
    Assign,
    /// `assume`
    Assume,
    /// `automatic`
    Automatic,
    /// `before`
    Before,
    /// `begin`
    Begin,
    /// `bind`
    Bind,
    /// `bins`
    Bins,
    /// `binsof`
    Binsof,
    /// `bit`
    Bit,
    /// `break`
    Break,
    /// `buf`
    Buf,
    /// `bufif0`
    Bufif0,
    /// `bufif1`
    Bufif1,
    /// `byte`
    Byte,
    /// `case`
    Case,
    /// `casex`
    Casex,
    /// `casez`
    Casez,
    /// `cell`
    Cell,
    /// `chandle`
    Chandle,
    /// `checker`
    Checker,
    /// `class`
    Class,
    /// `clocking`
    Clocking,
    /// `cmos`
    Cmos,
    /// `config`
    Config,
    /// `const`
    Const,
    /// `constraint`
    Constraint,
    /// `context`
    Context,
    /// `continue`
    Continue,
    /// `cover`
    Cover,
    /// `covergroup`
    Covergroup,
    /// `coverpoint`
    Coverpoint,
    /// `cross`
    Cross,
    /// `deassign`
    Deassign,
    /// `default`
    Default,
    /// `defparam`
    Defparam,
    /// `design`
    Design,
    /// `disable`
    Disable,
    /// `dist`
    Dist,
    /// `do`
    Do,
    /// `edge`
    Edge,
    /// `else`
    Else,
    /// `end`
    End,
    /// `endcase`
    Endcase,
    /// `endchecker`
    Endchecker,
    /// `endclass`
    Endclass,
    /// `endclocking`
    Endclocking,
    /// `endconfig`
    Endconfig,
    /// `endfunction`
    Endfunction,
    /// `endgenerate`
    Endgenerate,
    /// `endgroup`
    Endgroup,
    /// `endinterface`
    Endinterface,
    /// `endmodule`
    Endmodule,
    /// `endpackage`
    Endpackage,
    /// `endprimitive`
    Endprimitive,
    /// `endprogram`
    Endprogram,
    /// `endproperty`
    Endproperty,
    /// `endsequence`
    Endsequence,
    /// `endspecify`
    Endspecify,
    /// `endtable`
    Endtable,
    /// `endtask`
    Endtask,
    /// `enum`
    Enum,
    /// `event`
    Event,
    /// `eventually`
    Eventually,
    /// `expect`
    Expect,
    /// `export`
    Export,
    /// `extends`
    Extends,
    /// `extern`
    Extern,
    /// `final`
    Final,
    /// `first_match`
    FirstMatch,
    /// `for`
    For,
    /// `force`
    Force,
    /// `foreach`
    Foreach,
    /// `forever`
    Forever,
    /// `fork`
    Fork,
    /// `forkjoin`
    Forkjoin,
    /// `function`
    Function,
    /// `generate`
    Generate,
    /// `genvar`
    Genvar,
    /// `global`
    Global,
    /// `highz0`
    Highz0,
    /// `highz1`
    Highz1,
    /// `if`
    If,
    /// `iff`
    Iff,
    /// `ifnone`
    Ifnone,
    /// `ignore_bins`
    IgnoreBins,
    /// `illegal_bins`
    IllegalBins,
    /// `implements`
    Implements,
    /// `implies`
    Implies,
    /// `import`
    Import,
    /// `incdir`
    Incdir,
    /// `include`
    Include,
    /// `initial`
    Initial,
    /// `inout`
    Inout,
    /// `input`
    Input,
    /// `inside`
    Inside,
    /// `instance`
    Instance,
    /// `int`
    Int,
    /// `integer`
    Integer,
    /// `interconnect`
    Interconnect,
    /// `interface`
    Interface,
    /// `intersect`
    Intersect,
    /// `join`
    Join,
    /// `join_any`
    JoinAny,
    /// `join_none`
    JoinNone,
    /// `large`
    Large,
    /// `let`
    Let,
    /// `liblist`
    Liblist,
    /// `library`
    Library,
    /// `local`
    Local,
    /// `localparam`
    Localparam,
    /// `logic`
    Logic,
    /// `longint`
    Longint,
    /// `macromodule`
    Macromodule,
    /// `matches`
    Matches,
    /// `medium`
    Medium,
    /// `modport`
    Modport,
    /// `module`
    Module,
    /// `nand`
    Nand,
    /// `negedge`
    Negedge,
    /// `nettype`
    Nettype,
    /// `new`
    New,
    /// `nexttime`
    Nexttime,
    /// `nmos`
    Nmos,
    /// `nor`
    Nor,
    /// `noshowcancelled`
    Noshowcancelled,
    /// `not`
    Not,
    /// `notif0`
    Notif0,
    /// `notif1`
    Notif1,
    /// `null`
    Null,
    /// `or`
    Or,
    /// `output`
    Output,
    /// `package`
    Package,
    /// `packed`
    Packed,
    /// `parameter`
    Parameter,
    /// `pmos`
    Pmos,
    /// `posedge`
    Posedge,
    /// `primitive`
    Primitive,
    /// `priority`
    Priority,
    /// `program`
    Program,
    /// `property`
    Property,
    /// `protected`
    Protected,
    /// `pull0`
    Pull0,
    /// `pull1`
    Pull1,
    /// `pulldown`
    Pulldown,
    /// `pullup`
    Pullup,
    /// `pulsestyle_ondetect`
    PulsestyleOndetect,
    /// `pulsestyle_onevent`
    PulsestyleOnevent,
    /// `pure`
    Pure,
    /// `rand`
    Rand,
    /// `randc`
    Randc,
    /// `randcase`
    Randcase,
    /// `randsequence`
    Randsequence,
    /// `rcmos`
    Rcmos,
    /// `real`
    Real,
    /// `realtime`
    Realtime,
    /// `ref`
    Ref,
    /// `reg`
    Reg,
    /// `reject_on`
    RejectOn,
    /// `release`
    Release,
    /// `repeat`
    Repeat,
    /// `restrict`
    Restrict,
    /// `return`
    Return,
    /// `rnmos`
    Rnmos,
    /// `rpmos`
    Rpmos,
    /// `rtran`
    Rtran,
    /// `rtranif0`
    Rtranif0,
    /// `rtranif1`
    Rtranif1,
    /// `s_always`
    SAlways,
    /// `s_eventually`
    SEventually,
    /// `s_nexttime`
    SNexttime,
    /// `s_until`
    SUntil,
    /// `s_until_with`
    SUntilWith,
    /// `scalared`
    Scalared,
    /// `sequence`
    Sequence,
    /// `shortint`
    Shortint,
    /// `shortreal`
    Shortreal,
    /// `showcancelled`
    Showcancelled,
    /// `signed`
    Signed,
    /// `small`
    Small,
    /// `soft`
    Soft,
    /// `solve`
    Solve,
    /// `specify`
    Specify,
    /// `specparam`
    Specparam,
    /// `static`
    Static,
    /// `string`
    String,
    /// `strong`
    Strong,
    /// `strong0`
    Strong0,
    /// `strong1`
    Strong1,
    /// `struct`
    Struct,
    /// `super`
    Super,
    /// `supply0`
    Supply0,
    /// `supply1`
    Supply1,
    /// `sync_accept_on`
    SyncAcceptOn,
    /// `sync_reject_on`
    SyncRejectOn,
    /// `table`
    Table,
    /// `tagged`
    Tagged,
    /// `task`
    Task,
    /// `this`
    This,
    /// `throughout`
    Throughout,
    /// `time`
    Time,
    /// `timeprecision`
    Timeprecision,
    /// `timeunit`
    Timeunit,
    /// `tran`
    Tran,
    /// `tranif0`
    Tranif0,
    /// `tranif1`
    Tranif1,
    /// `tri`
    Tri,
    /// `tri0`
    Tri0,
    /// `tri1`
    Tri1,
    /// `triand`
    Triand,
    /// `trior`
    Trior,
    /// `trireg`
    Trireg,
    /// `type`
    Type,
    /// `typedef`
    Typedef,
    /// `union`
    Union,
    /// `unique`
    Unique,
    /// `unique0`
    Unique0,
    /// `unsigned`
    Unsigned,
    /// `until`
    Until,
    /// `until_with`
    UntilWith,
    /// `untyped`
    Untyped,
    /// `use`
    Use,
    /// `uwire`
    Uwire,
    /// `var`
    Var,
    /// `vectored`
    Vectored,
    /// `virtual`
    Virtual,
    /// `void`
    Void,
    /// `wait`
    Wait,
    /// `wait_order`
    WaitOrder,
    /// `wand`
    Wand,
    /// `weak`
    Weak,
    /// `weak0`
    Weak0,
    /// `weak1`
    Weak1,
    /// `while`
    While,
    /// `wildcard`
    Wildcard,
    /// `wire`
    Wire,
    /// `with`
    With,
    /// `within`
    Within,
    /// `wor`
    Wor,
    /// `xnor`
    Xnor,
    /// `xor`
    Xor,
}

impl Kw {
    /// The keyword spelled `s`, if it is one.
    pub fn lookup(s: &str) -> Option<Kw> {
        Some(match s {
            "accept_on" => Kw::AcceptOn,
            "alias" => Kw::Alias,
            "always" => Kw::Always,
            "always_comb" => Kw::AlwaysComb,
            "always_ff" => Kw::AlwaysFf,
            "always_latch" => Kw::AlwaysLatch,
            "and" => Kw::And,
            "assert" => Kw::Assert,
            "assign" => Kw::Assign,
            "assume" => Kw::Assume,
            "automatic" => Kw::Automatic,
            "before" => Kw::Before,
            "begin" => Kw::Begin,
            "bind" => Kw::Bind,
            "bins" => Kw::Bins,
            "binsof" => Kw::Binsof,
            "bit" => Kw::Bit,
            "break" => Kw::Break,
            "buf" => Kw::Buf,
            "bufif0" => Kw::Bufif0,
            "bufif1" => Kw::Bufif1,
            "byte" => Kw::Byte,
            "case" => Kw::Case,
            "casex" => Kw::Casex,
            "casez" => Kw::Casez,
            "cell" => Kw::Cell,
            "chandle" => Kw::Chandle,
            "checker" => Kw::Checker,
            "class" => Kw::Class,
            "clocking" => Kw::Clocking,
            "cmos" => Kw::Cmos,
            "config" => Kw::Config,
            "const" => Kw::Const,
            "constraint" => Kw::Constraint,
            "context" => Kw::Context,
            "continue" => Kw::Continue,
            "cover" => Kw::Cover,
            "covergroup" => Kw::Covergroup,
            "coverpoint" => Kw::Coverpoint,
            "cross" => Kw::Cross,
            "deassign" => Kw::Deassign,
            "default" => Kw::Default,
            "defparam" => Kw::Defparam,
            "design" => Kw::Design,
            "disable" => Kw::Disable,
            "dist" => Kw::Dist,
            "do" => Kw::Do,
            "edge" => Kw::Edge,
            "else" => Kw::Else,
            "end" => Kw::End,
            "endcase" => Kw::Endcase,
            "endchecker" => Kw::Endchecker,
            "endclass" => Kw::Endclass,
            "endclocking" => Kw::Endclocking,
            "endconfig" => Kw::Endconfig,
            "endfunction" => Kw::Endfunction,
            "endgenerate" => Kw::Endgenerate,
            "endgroup" => Kw::Endgroup,
            "endinterface" => Kw::Endinterface,
            "endmodule" => Kw::Endmodule,
            "endpackage" => Kw::Endpackage,
            "endprimitive" => Kw::Endprimitive,
            "endprogram" => Kw::Endprogram,
            "endproperty" => Kw::Endproperty,
            "endsequence" => Kw::Endsequence,
            "endspecify" => Kw::Endspecify,
            "endtable" => Kw::Endtable,
            "endtask" => Kw::Endtask,
            "enum" => Kw::Enum,
            "event" => Kw::Event,
            "eventually" => Kw::Eventually,
            "expect" => Kw::Expect,
            "export" => Kw::Export,
            "extends" => Kw::Extends,
            "extern" => Kw::Extern,
            "final" => Kw::Final,
            "first_match" => Kw::FirstMatch,
            "for" => Kw::For,
            "force" => Kw::Force,
            "foreach" => Kw::Foreach,
            "forever" => Kw::Forever,
            "fork" => Kw::Fork,
            "forkjoin" => Kw::Forkjoin,
            "function" => Kw::Function,
            "generate" => Kw::Generate,
            "genvar" => Kw::Genvar,
            "global" => Kw::Global,
            "highz0" => Kw::Highz0,
            "highz1" => Kw::Highz1,
            "if" => Kw::If,
            "iff" => Kw::Iff,
            "ifnone" => Kw::Ifnone,
            "ignore_bins" => Kw::IgnoreBins,
            "illegal_bins" => Kw::IllegalBins,
            "implements" => Kw::Implements,
            "implies" => Kw::Implies,
            "import" => Kw::Import,
            "incdir" => Kw::Incdir,
            "include" => Kw::Include,
            "initial" => Kw::Initial,
            "inout" => Kw::Inout,
            "input" => Kw::Input,
            "inside" => Kw::Inside,
            "instance" => Kw::Instance,
            "int" => Kw::Int,
            "integer" => Kw::Integer,
            "interconnect" => Kw::Interconnect,
            "interface" => Kw::Interface,
            "intersect" => Kw::Intersect,
            "join" => Kw::Join,
            "join_any" => Kw::JoinAny,
            "join_none" => Kw::JoinNone,
            "large" => Kw::Large,
            "let" => Kw::Let,
            "liblist" => Kw::Liblist,
            "library" => Kw::Library,
            "local" => Kw::Local,
            "localparam" => Kw::Localparam,
            "logic" => Kw::Logic,
            "longint" => Kw::Longint,
            "macromodule" => Kw::Macromodule,
            "matches" => Kw::Matches,
            "medium" => Kw::Medium,
            "modport" => Kw::Modport,
            "module" => Kw::Module,
            "nand" => Kw::Nand,
            "negedge" => Kw::Negedge,
            "nettype" => Kw::Nettype,
            "new" => Kw::New,
            "nexttime" => Kw::Nexttime,
            "nmos" => Kw::Nmos,
            "nor" => Kw::Nor,
            "noshowcancelled" => Kw::Noshowcancelled,
            "not" => Kw::Not,
            "notif0" => Kw::Notif0,
            "notif1" => Kw::Notif1,
            "null" => Kw::Null,
            "or" => Kw::Or,
            "output" => Kw::Output,
            "package" => Kw::Package,
            "packed" => Kw::Packed,
            "parameter" => Kw::Parameter,
            "pmos" => Kw::Pmos,
            "posedge" => Kw::Posedge,
            "primitive" => Kw::Primitive,
            "priority" => Kw::Priority,
            "program" => Kw::Program,
            "property" => Kw::Property,
            "protected" => Kw::Protected,
            "pull0" => Kw::Pull0,
            "pull1" => Kw::Pull1,
            "pulldown" => Kw::Pulldown,
            "pullup" => Kw::Pullup,
            "pulsestyle_ondetect" => Kw::PulsestyleOndetect,
            "pulsestyle_onevent" => Kw::PulsestyleOnevent,
            "pure" => Kw::Pure,
            "rand" => Kw::Rand,
            "randc" => Kw::Randc,
            "randcase" => Kw::Randcase,
            "randsequence" => Kw::Randsequence,
            "rcmos" => Kw::Rcmos,
            "real" => Kw::Real,
            "realtime" => Kw::Realtime,
            "ref" => Kw::Ref,
            "reg" => Kw::Reg,
            "reject_on" => Kw::RejectOn,
            "release" => Kw::Release,
            "repeat" => Kw::Repeat,
            "restrict" => Kw::Restrict,
            "return" => Kw::Return,
            "rnmos" => Kw::Rnmos,
            "rpmos" => Kw::Rpmos,
            "rtran" => Kw::Rtran,
            "rtranif0" => Kw::Rtranif0,
            "rtranif1" => Kw::Rtranif1,
            "s_always" => Kw::SAlways,
            "s_eventually" => Kw::SEventually,
            "s_nexttime" => Kw::SNexttime,
            "s_until" => Kw::SUntil,
            "s_until_with" => Kw::SUntilWith,
            "scalared" => Kw::Scalared,
            "sequence" => Kw::Sequence,
            "shortint" => Kw::Shortint,
            "shortreal" => Kw::Shortreal,
            "showcancelled" => Kw::Showcancelled,
            "signed" => Kw::Signed,
            "small" => Kw::Small,
            "soft" => Kw::Soft,
            "solve" => Kw::Solve,
            "specify" => Kw::Specify,
            "specparam" => Kw::Specparam,
            "static" => Kw::Static,
            "string" => Kw::String,
            "strong" => Kw::Strong,
            "strong0" => Kw::Strong0,
            "strong1" => Kw::Strong1,
            "struct" => Kw::Struct,
            "super" => Kw::Super,
            "supply0" => Kw::Supply0,
            "supply1" => Kw::Supply1,
            "sync_accept_on" => Kw::SyncAcceptOn,
            "sync_reject_on" => Kw::SyncRejectOn,
            "table" => Kw::Table,
            "tagged" => Kw::Tagged,
            "task" => Kw::Task,
            "this" => Kw::This,
            "throughout" => Kw::Throughout,
            "time" => Kw::Time,
            "timeprecision" => Kw::Timeprecision,
            "timeunit" => Kw::Timeunit,
            "tran" => Kw::Tran,
            "tranif0" => Kw::Tranif0,
            "tranif1" => Kw::Tranif1,
            "tri" => Kw::Tri,
            "tri0" => Kw::Tri0,
            "tri1" => Kw::Tri1,
            "triand" => Kw::Triand,
            "trior" => Kw::Trior,
            "trireg" => Kw::Trireg,
            "type" => Kw::Type,
            "typedef" => Kw::Typedef,
            "union" => Kw::Union,
            "unique" => Kw::Unique,
            "unique0" => Kw::Unique0,
            "unsigned" => Kw::Unsigned,
            "until" => Kw::Until,
            "until_with" => Kw::UntilWith,
            "untyped" => Kw::Untyped,
            "use" => Kw::Use,
            "uwire" => Kw::Uwire,
            "var" => Kw::Var,
            "vectored" => Kw::Vectored,
            "virtual" => Kw::Virtual,
            "void" => Kw::Void,
            "wait" => Kw::Wait,
            "wait_order" => Kw::WaitOrder,
            "wand" => Kw::Wand,
            "weak" => Kw::Weak,
            "weak0" => Kw::Weak0,
            "weak1" => Kw::Weak1,
            "while" => Kw::While,
            "wildcard" => Kw::Wildcard,
            "wire" => Kw::Wire,
            "with" => Kw::With,
            "within" => Kw::Within,
            "wor" => Kw::Wor,
            "xnor" => Kw::Xnor,
            "xor" => Kw::Xor,
            _ => return None,
        })
    }

    /// How the keyword is spelled.
    pub fn as_str(self) -> &'static str {
        match self {
            Kw::AcceptOn => "accept_on",
            Kw::Alias => "alias",
            Kw::Always => "always",
            Kw::AlwaysComb => "always_comb",
            Kw::AlwaysFf => "always_ff",
            Kw::AlwaysLatch => "always_latch",
            Kw::And => "and",
            Kw::Assert => "assert",
            Kw::Assign => "assign",
            Kw::Assume => "assume",
            Kw::Automatic => "automatic",
            Kw::Before => "before",
            Kw::Begin => "begin",
            Kw::Bind => "bind",
            Kw::Bins => "bins",
            Kw::Binsof => "binsof",
            Kw::Bit => "bit",
            Kw::Break => "break",
            Kw::Buf => "buf",
            Kw::Bufif0 => "bufif0",
            Kw::Bufif1 => "bufif1",
            Kw::Byte => "byte",
            Kw::Case => "case",
            Kw::Casex => "casex",
            Kw::Casez => "casez",
            Kw::Cell => "cell",
            Kw::Chandle => "chandle",
            Kw::Checker => "checker",
            Kw::Class => "class",
            Kw::Clocking => "clocking",
            Kw::Cmos => "cmos",
            Kw::Config => "config",
            Kw::Const => "const",
            Kw::Constraint => "constraint",
            Kw::Context => "context",
            Kw::Continue => "continue",
            Kw::Cover => "cover",
            Kw::Covergroup => "covergroup",
            Kw::Coverpoint => "coverpoint",
            Kw::Cross => "cross",
            Kw::Deassign => "deassign",
            Kw::Default => "default",
            Kw::Defparam => "defparam",
            Kw::Design => "design",
            Kw::Disable => "disable",
            Kw::Dist => "dist",
            Kw::Do => "do",
            Kw::Edge => "edge",
            Kw::Else => "else",
            Kw::End => "end",
            Kw::Endcase => "endcase",
            Kw::Endchecker => "endchecker",
            Kw::Endclass => "endclass",
            Kw::Endclocking => "endclocking",
            Kw::Endconfig => "endconfig",
            Kw::Endfunction => "endfunction",
            Kw::Endgenerate => "endgenerate",
            Kw::Endgroup => "endgroup",
            Kw::Endinterface => "endinterface",
            Kw::Endmodule => "endmodule",
            Kw::Endpackage => "endpackage",
            Kw::Endprimitive => "endprimitive",
            Kw::Endprogram => "endprogram",
            Kw::Endproperty => "endproperty",
            Kw::Endsequence => "endsequence",
            Kw::Endspecify => "endspecify",
            Kw::Endtable => "endtable",
            Kw::Endtask => "endtask",
            Kw::Enum => "enum",
            Kw::Event => "event",
            Kw::Eventually => "eventually",
            Kw::Expect => "expect",
            Kw::Export => "export",
            Kw::Extends => "extends",
            Kw::Extern => "extern",
            Kw::Final => "final",
            Kw::FirstMatch => "first_match",
            Kw::For => "for",
            Kw::Force => "force",
            Kw::Foreach => "foreach",
            Kw::Forever => "forever",
            Kw::Fork => "fork",
            Kw::Forkjoin => "forkjoin",
            Kw::Function => "function",
            Kw::Generate => "generate",
            Kw::Genvar => "genvar",
            Kw::Global => "global",
            Kw::Highz0 => "highz0",
            Kw::Highz1 => "highz1",
            Kw::If => "if",
            Kw::Iff => "iff",
            Kw::Ifnone => "ifnone",
            Kw::IgnoreBins => "ignore_bins",
            Kw::IllegalBins => "illegal_bins",
            Kw::Implements => "implements",
            Kw::Implies => "implies",
            Kw::Import => "import",
            Kw::Incdir => "incdir",
            Kw::Include => "include",
            Kw::Initial => "initial",
            Kw::Inout => "inout",
            Kw::Input => "input",
            Kw::Inside => "inside",
            Kw::Instance => "instance",
            Kw::Int => "int",
            Kw::Integer => "integer",
            Kw::Interconnect => "interconnect",
            Kw::Interface => "interface",
            Kw::Intersect => "intersect",
            Kw::Join => "join",
            Kw::JoinAny => "join_any",
            Kw::JoinNone => "join_none",
            Kw::Large => "large",
            Kw::Let => "let",
            Kw::Liblist => "liblist",
            Kw::Library => "library",
            Kw::Local => "local",
            Kw::Localparam => "localparam",
            Kw::Logic => "logic",
            Kw::Longint => "longint",
            Kw::Macromodule => "macromodule",
            Kw::Matches => "matches",
            Kw::Medium => "medium",
            Kw::Modport => "modport",
            Kw::Module => "module",
            Kw::Nand => "nand",
            Kw::Negedge => "negedge",
            Kw::Nettype => "nettype",
            Kw::New => "new",
            Kw::Nexttime => "nexttime",
            Kw::Nmos => "nmos",
            Kw::Nor => "nor",
            Kw::Noshowcancelled => "noshowcancelled",
            Kw::Not => "not",
            Kw::Notif0 => "notif0",
            Kw::Notif1 => "notif1",
            Kw::Null => "null",
            Kw::Or => "or",
            Kw::Output => "output",
            Kw::Package => "package",
            Kw::Packed => "packed",
            Kw::Parameter => "parameter",
            Kw::Pmos => "pmos",
            Kw::Posedge => "posedge",
            Kw::Primitive => "primitive",
            Kw::Priority => "priority",
            Kw::Program => "program",
            Kw::Property => "property",
            Kw::Protected => "protected",
            Kw::Pull0 => "pull0",
            Kw::Pull1 => "pull1",
            Kw::Pulldown => "pulldown",
            Kw::Pullup => "pullup",
            Kw::PulsestyleOndetect => "pulsestyle_ondetect",
            Kw::PulsestyleOnevent => "pulsestyle_onevent",
            Kw::Pure => "pure",
            Kw::Rand => "rand",
            Kw::Randc => "randc",
            Kw::Randcase => "randcase",
            Kw::Randsequence => "randsequence",
            Kw::Rcmos => "rcmos",
            Kw::Real => "real",
            Kw::Realtime => "realtime",
            Kw::Ref => "ref",
            Kw::Reg => "reg",
            Kw::RejectOn => "reject_on",
            Kw::Release => "release",
            Kw::Repeat => "repeat",
            Kw::Restrict => "restrict",
            Kw::Return => "return",
            Kw::Rnmos => "rnmos",
            Kw::Rpmos => "rpmos",
            Kw::Rtran => "rtran",
            Kw::Rtranif0 => "rtranif0",
            Kw::Rtranif1 => "rtranif1",
            Kw::SAlways => "s_always",
            Kw::SEventually => "s_eventually",
            Kw::SNexttime => "s_nexttime",
            Kw::SUntil => "s_until",
            Kw::SUntilWith => "s_until_with",
            Kw::Scalared => "scalared",
            Kw::Sequence => "sequence",
            Kw::Shortint => "shortint",
            Kw::Shortreal => "shortreal",
            Kw::Showcancelled => "showcancelled",
            Kw::Signed => "signed",
            Kw::Small => "small",
            Kw::Soft => "soft",
            Kw::Solve => "solve",
            Kw::Specify => "specify",
            Kw::Specparam => "specparam",
            Kw::Static => "static",
            Kw::String => "string",
            Kw::Strong => "strong",
            Kw::Strong0 => "strong0",
            Kw::Strong1 => "strong1",
            Kw::Struct => "struct",
            Kw::Super => "super",
            Kw::Supply0 => "supply0",
            Kw::Supply1 => "supply1",
            Kw::SyncAcceptOn => "sync_accept_on",
            Kw::SyncRejectOn => "sync_reject_on",
            Kw::Table => "table",
            Kw::Tagged => "tagged",
            Kw::Task => "task",
            Kw::This => "this",
            Kw::Throughout => "throughout",
            Kw::Time => "time",
            Kw::Timeprecision => "timeprecision",
            Kw::Timeunit => "timeunit",
            Kw::Tran => "tran",
            Kw::Tranif0 => "tranif0",
            Kw::Tranif1 => "tranif1",
            Kw::Tri => "tri",
            Kw::Tri0 => "tri0",
            Kw::Tri1 => "tri1",
            Kw::Triand => "triand",
            Kw::Trior => "trior",
            Kw::Trireg => "trireg",
            Kw::Type => "type",
            Kw::Typedef => "typedef",
            Kw::Union => "union",
            Kw::Unique => "unique",
            Kw::Unique0 => "unique0",
            Kw::Unsigned => "unsigned",
            Kw::Until => "until",
            Kw::UntilWith => "until_with",
            Kw::Untyped => "untyped",
            Kw::Use => "use",
            Kw::Uwire => "uwire",
            Kw::Var => "var",
            Kw::Vectored => "vectored",
            Kw::Virtual => "virtual",
            Kw::Void => "void",
            Kw::Wait => "wait",
            Kw::WaitOrder => "wait_order",
            Kw::Wand => "wand",
            Kw::Weak => "weak",
            Kw::Weak0 => "weak0",
            Kw::Weak1 => "weak1",
            Kw::While => "while",
            Kw::Wildcard => "wildcard",
            Kw::Wire => "wire",
            Kw::With => "with",
            Kw::Within => "within",
            Kw::Wor => "wor",
            Kw::Xnor => "xnor",
            Kw::Xor => "xor",
        }
    }

    /// Reserved: never a name.
    pub fn is_hard(self) -> bool {
        matches!(self, Kw::Always | Kw::Assign | Kw::Automatic | Kw::Begin | Kw::Case | Kw::Casex | Kw::Casez | Kw::Deassign | Kw::Default | Kw::Defparam | Kw::Disable | Kw::Else | Kw::End | Kw::Endcase | Kw::Endfunction | Kw::Endgenerate | Kw::Endmodule | Kw::Endprimitive | Kw::Endspecify | Kw::Endtable | Kw::Endtask | Kw::Event | Kw::For | Kw::Force | Kw::Forever | Kw::Fork | Kw::Function | Kw::Generate | Kw::Genvar | Kw::If | Kw::Initial | Kw::Inout | Kw::Input | Kw::Integer | Kw::Join | Kw::Localparam | Kw::Macromodule | Kw::Module | Kw::Negedge | Kw::Or | Kw::Output | Kw::Parameter | Kw::Posedge | Kw::Primitive | Kw::Real | Kw::Realtime | Kw::Reg | Kw::Release | Kw::Repeat | Kw::Signed | Kw::Specify | Kw::Specparam | Kw::Supply0 | Kw::Supply1 | Kw::Table | Kw::Task | Kw::Time | Kw::Tri | Kw::Unsigned | Kw::Wait | Kw::Wand | Kw::While | Kw::Wire | Kw::Wor)
    }

    /// Added by IEEE 1800 (a legal name in Verilog-2005 code; lint).
    pub fn is_sv(self) -> bool {
        matches!(self, Kw::AcceptOn | Kw::Alias | Kw::AlwaysComb | Kw::AlwaysFf | Kw::AlwaysLatch | Kw::Assert | Kw::Assume | Kw::Before | Kw::Bind | Kw::Bins | Kw::Binsof | Kw::Bit | Kw::Break | Kw::Byte | Kw::Chandle | Kw::Checker | Kw::Class | Kw::Clocking | Kw::Const | Kw::Constraint | Kw::Context | Kw::Continue | Kw::Cover | Kw::Covergroup | Kw::Coverpoint | Kw::Cross | Kw::Dist | Kw::Do | Kw::Endchecker | Kw::Endclass | Kw::Endclocking | Kw::Endgroup | Kw::Endinterface | Kw::Endpackage | Kw::Endprogram | Kw::Endproperty | Kw::Endsequence | Kw::Enum | Kw::Eventually | Kw::Expect | Kw::Export | Kw::Extends | Kw::Extern | Kw::Final | Kw::FirstMatch | Kw::Foreach | Kw::Forkjoin | Kw::Global | Kw::Iff | Kw::IgnoreBins | Kw::IllegalBins | Kw::Implements | Kw::Implies | Kw::Import | Kw::Inside | Kw::Int | Kw::Interconnect | Kw::Interface | Kw::Intersect | Kw::JoinAny | Kw::JoinNone | Kw::Let | Kw::Local | Kw::Logic | Kw::Longint | Kw::Matches | Kw::Modport | Kw::Nettype | Kw::New | Kw::Nexttime | Kw::Null | Kw::Package | Kw::Packed | Kw::Priority | Kw::Program | Kw::Property | Kw::Protected | Kw::Pure | Kw::Rand | Kw::Randc | Kw::Randcase | Kw::Randsequence | Kw::Ref | Kw::RejectOn | Kw::Restrict | Kw::Return | Kw::SAlways | Kw::SEventually | Kw::SNexttime | Kw::SUntil | Kw::SUntilWith | Kw::Sequence | Kw::Shortint | Kw::Shortreal | Kw::Soft | Kw::Solve | Kw::Static | Kw::String | Kw::Strong | Kw::Struct | Kw::Super | Kw::SyncAcceptOn | Kw::SyncRejectOn | Kw::Tagged | Kw::This | Kw::Throughout | Kw::Timeprecision | Kw::Timeunit | Kw::Type | Kw::Typedef | Kw::Union | Kw::Unique | Kw::Unique0 | Kw::Until | Kw::UntilWith | Kw::Untyped | Kw::Var | Kw::Virtual | Kw::Void | Kw::WaitOrder | Kw::Weak | Kw::Wildcard | Kw::With | Kw::Within)
    }
}
