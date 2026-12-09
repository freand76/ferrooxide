//! The syntax tree: what the source says, nothing resolved (IEEE 1800-2017 Annex A).
//!
//! Names are plain strings; whether `a.b` is a hierarchical name or a member, or `p::x` a
//! package item or a class member, is decided later (lowering, elaboration). Lists keep
//! source order. `Loc` is where the construct's first token is.

pub use crate::lexer::Number;

/// A place in a preprocessed file: its index (`crate::file_index`), line and column (from
/// 1; 0: no location, a synthesized construct). Messages print it through the file's line
/// map (`Display`: `file:line` in the source, through includes).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Loc {
    /// the file (`crate::file_index`; 0: none)
    pub file: u32,
    /// the line (from 1; 0: no location)
    pub line: u32,
    /// the column (from 1)
    pub col: u32,
}

impl Loc {
    /// no location
    pub const NONE: Loc = Loc { file: 0, line: 0, col: 0 };

    /// There is no location.
    pub fn is_none(self) -> bool {
        self.line == 0
    }

    /// The name of the preprocessed file.
    pub fn file_name(self) -> String {
        crate::file_name(self.file)
    }

    /// The name of the preprocessed file, or `file` where there is no location.
    pub fn file_or(self, file: &str) -> String {
        if self.file == 0 {
            file.to_string()
        } else {
            self.file_name()
        }
    }

    /// `file:line` in the source (`file`: the preprocessed file where `self` has none).
    pub fn at(self, file: &str) -> String {
        crate::loc_str(&self.file_or(file), self.line)
    }

    /// `self`, or `other` where `self` has no location.
    pub fn or(self, other: Loc) -> Loc {
        if self.is_none() {
            other
        } else {
            self
        }
    }
}

/// Only the line: `{:?}` of a tree or AST node serves as a key in places, where the same
/// construct at another column is the same.
impl std::fmt::Debug for Loc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.line.fmt(f)
    }
}

impl std::fmt::Display for Loc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&crate::loc_str(&self.file_name(), self.line))
    }
}

/// One source file (after preprocessing).
#[derive(Clone, Debug)]
pub struct SourceFile {
    /// its name
    pub name: String,
    /// its items
    pub items: Vec<Description>,
}

/// A top-level item of a source file.
#[derive(Clone, Debug)]
pub enum Description {
    /// module, macromodule, interface, program, checker
    Module(ModuleDecl),
    /// a user-defined primitive
    Udp(UdpDecl),
    /// a package
    Package(PackageDecl),
    /// a configuration
    Config(ConfigDecl),
    /// a file-scope (`$unit`) item: declarations, typedefs, subroutines, classes, imports,
    /// `bind`, ...
    Item(Item),
    /// a compiler directive
    Directive(Directive, Loc),
}

/// Compiler directives the preprocessor passes on (in source order).
#[derive(Clone, Debug, PartialEq)]
pub enum Directive {
    /// unit, precision (powers of ten of seconds)
    Timescale(i32, i32),
    /// `default_nettype (the net type or "none")
    DefaultNettype(String),
    /// `unconnected_drive pull1 (Some(true)) / pull0 / `nounconnected_drive (None)
    UnconnectedDrive(Option<bool>),
    /// `begin_keywords "version" (Some), `end_keywords (None)
    Keywords(Option<String>),
    /// `resetall
    ResetAll,
}

/// What kind of design element a `ModuleDecl` is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModuleKind {
    /// `module`
    Module,
    /// `macromodule`
    Macromodule,
    /// `interface`
    Interface,
    /// `program`
    Program,
    /// `checker`
    Checker,
}

/// A lifetime as written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lifetime {
    /// `static`
    Static,
    /// `automatic`
    Automatic,
}

/// A module, macromodule, interface, program or checker.
#[derive(Clone, Debug)]
pub struct ModuleDecl {
    /// its kind
    pub kind: ModuleKind,
    /// its name
    pub name: String,
    /// `static` / `automatic` (None: not given)
    pub lifetime: Option<Lifetime>,
    /// `extern module`: a prototype without a body
    pub extern_: bool,
    /// `import p::*;` in the header
    pub imports: Vec<Import>,
    /// `#( ... )`: None without one
    pub params: Option<Vec<ParamDecl>>,
    /// its ports
    pub ports: Ports,
    /// its items
    pub items: Vec<Item>,
    /// where it starts
    pub loc: Loc,
}

/// The port list of a module.
#[derive(Clone, Debug)]
pub enum Ports {
    /// no port list
    None,
    /// `(a, b[3:0], .c(x), {d, e}, )`: port expressions (an empty entry is an unconnected port)
    NonAnsi(Vec<PortExpr>),
    /// `(input logic a, output b, bus_if.mp c)`
    Ansi(Vec<AnsiPort>),
    /// `(.*)` (checkers, extern modules)
    Wildcard,
    /// `(input logic a, sequence s, event clk = $inferred_clock)`: the formal arguments of a
    /// checker (IEEE 1800-2017 17.2)
    Checker(Vec<TfPort>),
}

/// A port of a non-ANSI port list.
#[derive(Clone, Debug)]
pub struct PortExpr {
    /// `.name(...)`: the explicit external name
    pub name: Option<String>,
    /// the port expression (None: empty)
    pub expr: Option<Expr>,
    /// where it starts
    pub loc: Loc,
}

/// A port direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    /// `input`
    Input,
    /// `output`
    Output,
    /// `inout`
    Inout,
    /// `ref`
    Ref,
    /// `const ref`
    ConstRef,
}

/// An ANSI port as written: what is omitted is inherited from the previous port (IEEE 1800
/// 23.2.2.3), which the lowering applies.
#[derive(Clone, Debug)]
pub struct AnsiPort {
    /// the direction (None: inherited)
    pub dir: Option<Dir>,
    /// the net/data type or interface part
    pub header: PortHeader,
    /// its name
    pub name: String,
    /// its unpacked dimensions
    pub dims: Vec<Dim>,
    /// a default value (`input int a = 1`)
    pub default: Option<Expr>,
    /// `.name(expr)` explicit port
    pub expr: Option<Option<Expr>>,
    /// where it starts
    pub loc: Loc,
}

/// The type part of an ANSI port as written.
#[derive(Clone, Debug)]
pub enum PortHeader {
    /// nothing but the name (everything inherited)
    None,
    /// a net type and/or data type: `wire logic [3:0]`, `var int`, `[7:0]`, `signed`
    Data {
        /// a net type keyword
        net: Option<NetTypeKw>,
        /// `var` written
        var: bool,
        /// its type
        ty: DataType,
    },
    /// interface port: `bus_if b`, `bus_if.master b`, `interface b`, `interface.mp b`
    Interface {
        /// its name
        name: Option<String>,
        /// the modport (`.mp`)
        modport: Option<String>,
    },
}

// ---------------------------------------------------------------- types

/// A data type as written.
#[derive(Clone, Debug)]
pub struct DataType {
    /// its kind
    pub kind: TypeKind,
    /// `signed` / `unsigned` (None: not given)
    pub signed: Option<bool>,
    /// packed dimensions after the type
    pub packed: Vec<Dim>,
    /// where it starts
    pub loc: Loc,
}

/// An integer type keyword.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntKw {
    /// `bit`
    Bit,
    /// `logic`
    Logic,
    /// `reg`
    Reg,
    /// `byte`
    Byte,
    /// `shortint`
    Shortint,
    /// `int`
    Int,
    /// `longint`
    Longint,
    /// `integer`
    Integer,
    /// `time`
    Time,
}

/// A real type keyword.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RealKw {
    /// `real`
    Real,
    /// `realtime`
    Realtime,
    /// `shortreal`
    Shortreal,
}

/// The kind of a data type.
#[derive(Clone, Debug)]
pub enum TypeKind {
    /// no type keyword (only signing and/or packed dimensions, or nothing)
    Implicit,
    /// an integer type
    Int(IntKw),
    /// a real type
    Real(RealKw),
    /// `string`
    String,
    /// `chandle`
    Chandle,
    /// `event`
    Event,
    /// `void`
    Void,
    /// a struct or union
    Struct(Box<StructType>),
    /// an enum
    Enum(Box<EnumType>),
    /// a type name, possibly scoped (`p::T`, `C#(int)::T`, `$unit::T`)
    Named(Box<Name>),
    /// `virtual [interface] bus_if #(...) .mp`
    VirtualInterface {
        /// its name
        name: String,
        /// its parameters
        params: Option<Vec<ParamArg>>,
        /// the modport
        modport: Option<String>,
    },
    /// `type(expr)` / `type(data_type)`
    TypeOf(Box<Expr>),
}

/// A struct or union type.
#[derive(Clone, Debug)]
pub struct StructType {
    /// a union
    pub union: bool,
    /// `tagged`
    pub tagged: bool,
    /// `union soft`
    pub soft: bool,
    /// `packed`
    pub packed: bool,
    /// its members
    pub members: Vec<StructMember>,
}

/// A member declaration of a struct or union.
#[derive(Clone, Debug)]
pub struct StructMember {
    /// `rand` / `randc`
    pub rand: Option<Kw>,
    /// its type
    pub ty: DataType,
    /// the names declared
    pub decls: Vec<Declarator>,
    /// where it starts
    pub loc: Loc,
}

/// An enum type.
#[derive(Clone, Debug)]
pub struct EnumType {
    /// the base type (None: `int`)
    pub base: Option<DataType>,
    /// its items
    pub items: Vec<EnumItem>,
}

/// One item of an enum: a name or a range of names.
#[derive(Clone, Debug)]
pub struct EnumItem {
    /// its name
    pub name: String,
    /// `name[N]` / `name[N:M]`: a range of names
    pub range: Option<(Expr, Option<Expr>)>,
    /// its value
    pub value: Option<Expr>,
    /// where it starts
    pub loc: Loc,
}

use super::kw::Kw;

/// A dimension, packed or unpacked.
#[derive(Clone, Debug)]
pub enum Dim {
    /// `[a:b]`
    Range(Expr, Expr),
    /// `[n]` (unpacked: `[0:n-1]`)
    Size(Expr),
    /// `[]` dynamic array
    Unsized,
    /// `[$]` / `[$:max]` queue
    Queue(Option<Expr>),
    /// `[*]` (None) or `[type]` associative array
    Assoc(Option<DataType>),
}

// ---------------------------------------------------------------- names

/// A possibly scoped, possibly hierarchical name used as a type or as a scope prefix:
/// `T`, `p::T`, `C#(int)::T`, `$unit::x`, `local::x`.
#[derive(Clone, Debug)]
pub struct Name {
    /// scope parts before the last `::`
    pub scopes: Vec<NamePart>,
    /// its name
    pub name: String,
    /// `C#(int)`: parameter values of a class type
    pub params: Option<Vec<ParamArg>>,
    /// where it starts
    pub loc: Loc,
}

/// A scope part of a `Name`.
#[derive(Clone, Debug)]
pub struct NamePart {
    /// its name
    pub name: String,
    /// class parameter values `C#(...)::`
    pub params: Option<Vec<ParamArg>>,
}

// ---------------------------------------------------------------- items

/// An attribute of an attribute instance: `name` or `name = value`.
#[derive(Clone, Debug)]
pub struct AttrSpec {
    /// its name
    pub name: String,
    /// its value (a constant expression)
    pub value: Option<Expr>,
    /// where it is
    pub loc: Loc,
}

/// An item of a module, interface, program, package, class, block or file scope.
#[derive(Clone, Debug)]
pub enum Item {
    /// a net declaration
    Net(NetDecl),
    /// a variable declaration
    Var(VarDecl),
    /// non-ANSI port declaration in a module or subroutine body
    Port(PortDecl),
    /// a parameter declaration
    Param(ParamDecl),
    /// a typedef
    Typedef(Typedef),
    /// `import p::x;` / `import p::*;`
    Import(Vec<Import>, Loc),
    /// `export p::x;` / `export *::*;`: (package or "*", name or "*")
    Export(Vec<(String, String)>, Loc),
    /// `genvar i, j;`
    Genvar(Vec<(String, Loc)>),
    /// `assign ...`
    ContAssign(ContAssign),
    /// `alias a = b = c;`
    NetAlias(Vec<Expr>, Loc),
    /// an initial / always / final block
    Process(Process),
    /// a function or task
    Subroutine(Box<Subroutine>),
    /// a DPI import or export
    Dpi(Box<DpiDecl>),
    /// module / interface / program / checker / UDP instances (or a gate named by a user name)
    Instances(Instances),
    /// gate instances
    Gates(Gates),
    /// `generate ... endgenerate`
    Generate(Vec<Item>, Loc),
    /// a generate loop
    GenFor(Box<GenFor>),
    /// a generate `if`
    GenIf(Box<GenIf>),
    /// a generate `case`
    GenCase(Box<GenCase>),
    /// `begin : name ... end` in a generate region
    GenBlock(GenBlock),
    /// `defparam a = 1, b = 2;`
    Defparam(Vec<(Expr, Expr)>, Loc),
    /// a specify block
    Specify(Vec<SpecifyItem>, Loc),
    /// `modport ...;`
    Modport(Vec<Modport>, Loc),
    /// a clocking block
    Clocking(Box<ClockingDecl>),
    /// `default clocking name;` / `global clocking name;` referencing a block
    ClockingRef {
        /// `global` (else `default`)
        global: bool,
        /// its name
        name: String,
        /// where it starts
        loc: Loc,
    },
    /// `default disable iff (e);`
    DefaultDisable(Expr, Loc),
    /// a concurrent assertion item (`assert property ...` at module level)
    Assertion(Box<Assertion>),
    /// a property declaration
    Property(Box<PropertyDecl>),
    /// a sequence declaration
    Sequence(Box<SequenceDecl>),
    /// a `let` declaration
    Let(Box<LetDecl>),
    /// a covergroup
    Covergroup(Box<Covergroup>),
    /// a class
    Class(Box<ClassDecl>),
    /// `constraint C::name { ... }` outside its class
    Constraint(Box<ConstraintDecl>),
    /// a `bind` directive
    Bind(Box<Bind>),
    /// a module/interface/program declared inside another
    Module(Box<ModuleDecl>),
    /// `timeunit` / `timeprecision`
    Timeunits {
        /// the time unit: (value, power of ten of seconds)
        unit: Option<(f64, i32)>,
        /// the time precision: (value, power of ten of seconds)
        precision: Option<(f64, i32)>,
        /// where it starts
        loc: Loc,
    },
    /// `$error(...)` & co. as an elaboration-time item
    ElabTask {
        /// its name
        name: String,
        /// the arguments
        args: Vec<Arg>,
        /// where it starts
        loc: Loc,
    },
    /// `nettype T name [with f];`
    Nettype {
        /// its type
        ty: DataType,
        /// its name
        name: String,
        /// the resolution function
        resolve: Option<Name>,
        /// where it starts
        loc: Loc,
    },
    /// a compiler directive
    Directive(Directive, Loc),
    /// a lone `;`
    Empty(Loc),
    /// the attribute instances `(* ... *)` before the next item (IEEE 1800-2017 5.12)
    Attributes(Vec<AttrSpec>, Loc),
}

/// A net type keyword.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetTypeKw {
    /// `wire`
    Wire,
    /// `tri`
    Tri,
    /// `tri0`
    Tri0,
    /// `tri1`
    Tri1,
    /// `supply0`
    Supply0,
    /// `supply1`
    Supply1,
    /// `wand`
    Wand,
    /// `wor`
    Wor,
    /// `triand`
    Triand,
    /// `trior`
    Trior,
    /// `trireg`
    Trireg,
    /// `uwire`
    Uwire,
    /// `interconnect`
    Interconnect,
}

/// A drive strength `(strong0, weak1)` or charge strength `(small)`, as written.
#[derive(Clone, Debug, PartialEq)]
pub enum Strength {
    /// the 0 and 1 strengths (the second may be missing, as for `highz1`)
    Drive(Kw, Option<Kw>),
    /// a charge strength of a `trireg`
    Charge(Kw),
}

/// A delay as written.
#[derive(Clone, Debug)]
pub enum Delay {
    /// `#5`, `#d`, `#1ns`, `#(e)`
    Value(Expr),
    /// `#(rise, fall [, turn-off])` (each may be min:typ:max)
    List(Vec<Expr>),
}

/// A net declaration.
#[derive(Clone, Debug)]
pub struct NetDecl {
    /// None: a user-defined nettype `my_net x;` (then `user` is its name)
    pub net: Option<NetTypeKw>,
    /// the user-defined nettype
    pub user: Option<Name>,
    /// the drive or charge strength
    pub strength: Option<Strength>,
    /// `vectored` / `scalared`
    pub vectored: Option<Kw>,
    /// its type
    pub ty: DataType,
    /// the delay
    pub delay: Option<Delay>,
    /// the names declared
    pub decls: Vec<Declarator>,
    /// where it starts
    pub loc: Loc,
}

/// A variable declaration.
#[derive(Clone, Debug)]
pub struct VarDecl {
    /// `const`
    pub const_: bool,
    /// `var` written
    pub var: bool,
    /// `static` / `automatic` (None: not given)
    pub lifetime: Option<Lifetime>,
    /// its type
    pub ty: DataType,
    /// the names declared
    pub decls: Vec<Declarator>,
    /// where it starts
    pub loc: Loc,
}

/// One declared name: its unpacked dimensions and initial value.
#[derive(Clone, Debug)]
pub struct Declarator {
    /// its name
    pub name: String,
    /// its unpacked dimensions
    pub dims: Vec<Dim>,
    /// its initial value
    pub init: Option<Expr>,
    /// where it starts
    pub loc: Loc,
}

/// A non-ANSI port declaration (`input [3:0] a, b;`).
#[derive(Clone, Debug)]
pub struct PortDecl {
    /// the direction
    pub dir: Dir,
    /// a net type keyword
    pub net: Option<NetTypeKw>,
    /// `var` written
    pub var: bool,
    /// an interface port declared in the body (`bus_if.mp p;` is not legal, kept for checkers)
    pub ty: DataType,
    /// the names declared
    pub decls: Vec<Declarator>,
    /// where it starts
    pub loc: Loc,
}

/// What a parameter declaration declares.
#[derive(Clone, Debug)]
pub enum ParamKind {
    /// `parameter [type] a = 1, b = 2`
    Value {
        /// its type
        ty: DataType,
        /// the parameters
        assigns: Vec<Declarator>,
    },
    /// `parameter type T = int, U`
    Type {
        /// the type parameters: (name, default type, location)
        assigns: Vec<(String, Option<DataType>, Loc)>,
    },
}

/// A `parameter` / `localparam` / `specparam` declaration.
#[derive(Clone, Debug)]
pub struct ParamDecl {
    /// `parameter`, `localparam` or `specparam` (None in a parameter port list entry without
    /// a keyword)
    pub kw: Option<Kw>,
    /// what it declares
    pub kind: ParamKind,
    /// where it starts
    pub loc: Loc,
}

/// A typedef.
#[derive(Clone, Debug)]
pub enum Typedef {
    /// `typedef T name [dims];`
    Type {
        /// the type defined
        ty: DataType,
        /// its name
        name: String,
        /// its unpacked dimensions
        dims: Vec<Dim>,
        /// where it starts
        loc: Loc,
    },
    /// `typedef [enum|struct|union|class|interface class] name;`
    Forward {
        /// the keyword (`enum`, `struct`, `union`, `class`)
        kind: Option<Kw>,
        /// `typedef interface class name;`
        interface_class: bool,
        /// its name
        name: String,
        /// where it starts
        loc: Loc,
    },
    /// `typedef iface_inst.T name;`
    IfaceType {
        /// the interface instance
        iface: String,
        /// the type's name in the interface
        ty: String,
        /// its name
        name: String,
        /// where it starts
        loc: Loc,
    },
}

/// An import of a package item or of all of them.
#[derive(Clone, Debug)]
pub struct Import {
    /// the package
    pub package: String,
    /// None: `*`
    pub name: Option<String>,
    /// where it starts
    pub loc: Loc,
}

/// A continuous assignment.
#[derive(Clone, Debug)]
pub struct ContAssign {
    /// the drive strength
    pub strength: Option<Strength>,
    /// the delay
    pub delay: Option<Delay>,
    /// the assignments: (target, value, location)
    pub assigns: Vec<(Expr, Expr, Loc)>,
    /// where it starts
    pub loc: Loc,
}

/// The kind of a procedural block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcKind {
    /// `initial`
    Initial,
    /// `always`
    Always,
    /// `always_comb`
    AlwaysComb,
    /// `always_ff`
    AlwaysFf,
    /// `always_latch`
    AlwaysLatch,
    /// `final`
    Final,
}

/// A procedural block.
#[derive(Clone, Debug)]
pub struct Process {
    /// its kind
    pub kind: ProcKind,
    /// its body
    pub body: Stmt,
    /// where it starts
    pub loc: Loc,
}

/// A function or task (also a prototype, a method or an out-of-class body).
#[derive(Clone, Debug)]
pub struct Subroutine {
    /// a task (else a function)
    pub is_task: bool,
    /// class method qualifiers as written: virtual, pure, extern, static, local, protected
    pub quals: Vec<Kw>,
    /// `static` / `automatic` (None: not given)
    pub lifetime: Option<Lifetime>,
    /// return type (functions; `void`); None: implicit
    pub ret: Option<DataType>,
    /// possibly `Class::name` for an out-of-class body; `new` for constructors
    pub name: Name,
    /// `task a.t()`: a task of interface port `a`, which its modport exports (IEEE
    /// 1800-2017 25.7.4)
    pub iface: Option<String>,
    /// ANSI port list (None: no parentheses)
    pub ports: Option<Vec<TfPort>>,
    /// declarations and statements of the body (None: a prototype)
    pub body: Option<(Vec<Item>, Vec<Stmt>)>,
    /// where it starts
    pub loc: Loc,
}

/// A port of a function or task.
#[derive(Clone, Debug)]
pub struct TfPort {
    /// `local` (a local variable formal argument of a sequence or property, IEEE 1800-2017
    /// 16.8.2)
    pub local: bool,
    /// the direction (None: inherited)
    pub dir: Option<Dir>,
    /// `var` written
    pub var: bool,
    /// as written (inherits from the previous port when it has no type and no direction)
    pub ty: Option<DataType>,
    /// its name (empty: none, in a prototype)
    pub name: String,
    /// its unpacked dimensions
    pub dims: Vec<Dim>,
    /// its default value
    pub default: Option<Expr>,
    /// where it starts
    pub loc: Loc,
}

/// A DPI import or export.
#[derive(Clone, Debug)]
pub struct DpiDecl {
    /// an import (else an export)
    pub import: bool,
    /// "DPI-C" / "DPI"
    pub spec: String,
    /// `context` / `pure`
    pub property: Option<Kw>,
    /// the C name (`c_name = name`)
    pub c_name: Option<String>,
    /// import: the prototype; export: `function name` / `task name`
    pub proto: Subroutine,
    /// where it starts
    pub loc: Loc,
}

/// A parameter value of an instance or a class specialization.
#[derive(Clone, Debug)]
pub enum ParamArg {
    /// a value by position
    Positional(Expr),
    /// an empty position `#( , 4)`
    Empty,
    /// `.name(value)` (None: `.name()`)
    Named(String, Option<Expr>),
}

/// A port connection of an instance.
#[derive(Clone, Debug)]
pub enum PortConn {
    /// a connection by position (None: empty)
    Positional(Option<Expr>),
    /// `.name(expr)` / `.name()` (Some(None)) / `.name` (None)
    Named(String, Option<Option<Expr>>),
    /// `.*`
    Wildcard,
}

/// One instance of an `Instances` item.
#[derive(Clone, Debug)]
pub struct Instance {
    /// None: an unnamed instance
    pub name: Option<String>,
    /// its unpacked dimensions
    pub dims: Vec<Dim>,
    /// its port connections
    pub conns: Vec<PortConn>,
    /// where it starts
    pub loc: Loc,
}

/// Instances of a module, interface, program, checker or UDP.
#[derive(Clone, Debug)]
pub struct Instances {
    /// the module (or UDP) name
    pub module: String,
    /// its parameters
    pub params: Option<Vec<ParamArg>>,
    /// the instances
    pub insts: Vec<Instance>,
    /// where it starts
    pub loc: Loc,
}

/// One gate instance.
#[derive(Clone, Debug)]
pub struct GateInst {
    /// its name
    pub name: Option<String>,
    /// its unpacked dimensions
    pub dims: Vec<Dim>,
    /// its terminals (the output(s) first)
    pub terms: Vec<Expr>,
    /// where it starts
    pub loc: Loc,
}

/// Gate instances (`and #2 g1(o, a, b), g2(...);`).
#[derive(Clone, Debug)]
pub struct Gates {
    /// the gate keyword
    pub kind: Kw,
    /// the drive strength
    pub strength: Option<Strength>,
    /// the delay
    pub delay: Option<Delay>,
    /// the instances
    pub insts: Vec<GateInst>,
    /// where it starts
    pub loc: Loc,
}

/// A generate block (or the body of a generate construct).
#[derive(Clone, Debug)]
pub struct GenBlock {
    /// its name
    pub name: Option<String>,
    /// written with `begin ... end` (a block of a conditional without it that is just
    /// another conditional makes no scope of its own, IEEE 1800 27.5)
    pub begin: bool,
    /// its items
    pub items: Vec<Item>,
    /// where it starts
    pub loc: Loc,
}

/// A generate `for` loop.
#[derive(Clone, Debug)]
pub struct GenFor {
    /// `genvar` written in the header
    pub genvar: bool,
    /// the loop variable
    pub var: String,
    /// the start value
    pub init: Expr,
    /// the condition
    pub cond: Expr,
    /// the step as written: `i = i + 1`, `i++`, `i += 2`
    pub step: Stmt,
    /// its body
    pub body: GenBlock,
    /// where it starts
    pub loc: Loc,
}

/// A generate `if`.
#[derive(Clone, Debug)]
pub struct GenIf {
    /// the condition
    pub cond: Expr,
    /// the block when the condition holds
    pub then_: GenBlock,
    /// the block otherwise
    pub else_: Option<GenBlock>,
    /// where it starts
    pub loc: Loc,
}

/// A generate `case`.
#[derive(Clone, Debug)]
pub struct GenCase {
    /// the expression
    pub expr: Expr,
    /// labels (empty: default) and the body
    pub arms: Vec<(Vec<Expr>, GenBlock)>,
    /// where it starts
    pub loc: Loc,
}

/// A modport.
#[derive(Clone, Debug)]
pub struct Modport {
    /// its name
    pub name: String,
    /// its ports
    pub ports: Vec<ModportPort>,
    /// where it starts
    pub loc: Loc,
}

/// A port of a modport.
#[derive(Clone, Debug)]
pub enum ModportPort {
    /// `input a, .b(expr)` (expr for an explicit port)
    Simple {
        /// the direction
        dir: Dir,
        /// its name
        name: String,
        /// the port expression (`.b(expr)`)
        expr: Option<Expr>,
    },
    /// `clocking cb`
    Clocking(String),
    /// `import f, task t(...)` / `export ...`
    Tf {
        /// `import` (else `export`)
        import: bool,
        /// its name
        name: String,
        /// the prototype (None: by name only)
        proto: Option<Box<Subroutine>>,
    },
}

/// A user-defined primitive.
#[derive(Clone, Debug)]
pub struct UdpDecl {
    /// its name
    pub name: String,
    /// its ports
    pub ports: Vec<String>,
    /// port declarations (ANSI ones also appear here)
    pub decls: Vec<Item>,
    /// `initial q = 1'b0;`
    pub init: Option<(String, Expr)>,
    /// the raw table rows: inputs, current state (sequential), output
    pub rows: Vec<(Vec<String>, Option<String>, String)>,
    /// where it starts
    pub loc: Loc,
}

/// A package.
#[derive(Clone, Debug)]
pub struct PackageDecl {
    /// its name
    pub name: String,
    /// `static` / `automatic` (None: not given)
    pub lifetime: Option<Lifetime>,
    /// its items
    pub items: Vec<Item>,
    /// where it starts
    pub loc: Loc,
}

/// A configuration (kept as text; not used).
#[derive(Clone, Debug)]
pub struct ConfigDecl {
    /// its name
    pub name: String,
    /// `design lib.cell ...;`
    pub design: Vec<String>,
    /// the rules, kept as text
    pub rules: Vec<String>,
    /// where it starts
    pub loc: Loc,
}

/// `bind target[: instances] module #(...) inst(...);`
#[derive(Clone, Debug)]
pub struct Bind {
    /// the target module (or instance path) and optional instance list after `:`
    pub target: Expr,
    /// the instances of the target to bind into (after `:`)
    pub targets: Vec<Expr>,
    /// the instance bound
    pub inst: Instances,
    /// where it starts
    pub loc: Loc,
}

// ---------------------------------------------------------------- specify

/// An item of a specify block.
#[derive(Clone, Debug)]
pub enum SpecifyItem {
    /// `specparam ...;`
    Specparam(ParamDecl),
    /// a module path delay
    Path(Box<SpecPath>),
    /// `$setup(data, posedge clk, 3, notifier);` & co.: the arguments as written
    TimingCheck {
        /// its name
        name: String,
        /// the arguments
        args: Vec<Option<TimingCheckArg>>,
        /// where it starts
        loc: Loc,
    },
    /// `pulsestyle_onevent a;`, `showcancelled b;` ...
    Pulse {
        /// the keyword
        kw: Kw,
        /// the outputs it applies to
        outputs: Vec<Expr>,
        /// where it starts
        loc: Loc,
    },
}

/// An argument of a timing check.
#[derive(Clone, Debug)]
pub struct TimingCheckArg {
    /// posedge / negedge / edge [01, 10]
    pub edge: Option<Edge>,
    /// the signal
    pub expr: Expr,
    /// `&&& cond`
    pub cond: Option<Expr>,
}

/// A module path: `(a, b => q) = (1, 2);` and its forms.
#[derive(Clone, Debug)]
pub struct SpecPath {
    /// `if (c)` (Some(Some)), `ifnone` (Some(None))
    pub cond: Option<Option<Expr>>,
    /// the source edge (edge-sensitive paths)
    pub edge: Option<Edge>,
    /// the sources
    pub srcs: Vec<Expr>,
    /// `=>` (parallel) / `*>` (full), with polarity `+` / `-`
    pub full: bool,
    /// `+` / `-`
    pub polarity: Option<char>,
    /// the destinations
    pub dsts: Vec<Expr>,
    /// edge-sensitive path: `(posedge clk => (q +: d))`: the data source
    pub data: Option<Expr>,
    /// the delays
    pub delays: Delay,
    /// where it starts
    pub loc: Loc,
}

// ---------------------------------------------------------------- statements

/// A statement.
#[derive(Clone, Debug)]
pub struct Stmt {
    /// its kind
    pub kind: StmtKind,
    /// `label: stmt`
    pub label: Option<String>,
    /// where it starts
    pub loc: Loc,
}

/// How a `fork` ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Join {
    /// `join`
    All,
    /// `join_any`
    Any,
    /// `join_none`
    None,
}

/// A case keyword.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaseKw {
    /// `case`
    Case,
    /// `casez`
    Casez,
    /// `casex`
    Casex,
}

/// How case items match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaseMode {
    /// by value
    Normal,
    /// `case ... inside`: set membership
    Inside,
    /// `case ... matches`: patterns
    Matches,
}

/// `unique`, `unique0`, `priority`
pub type Qualifier = Option<Kw>;

/// An assignment operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssignOp {
    /// `=`
    Eq,
    /// `+=`
    Add,
    /// `-=`
    Sub,
    /// `*=`
    Mul,
    /// `/=`
    Div,
    /// `%=`
    Mod,
    /// `&=`
    And,
    /// `|=`
    Or,
    /// `^=`
    Xor,
    /// `<<=`
    Shl,
    /// `>>=`
    Shr,
    /// `<<<=`
    AShl,
    /// `>>>=`
    AShr,
}

/// The kind of a statement.
#[derive(Clone, Debug)]
pub enum StmtKind {
    /// `;`
    Null,
    /// `begin` / `fork`: declarations, then statements
    Block {
        /// the join kind (None: `begin`)
        fork: Option<Join>,
        /// its name
        name: Option<String>,
        /// its declarations
        decls: Vec<Item>,
        /// the statements
        stmts: Vec<Stmt>,
    },
    /// blocking (`op` Eq or compound) assignment
    Assign {
        /// the target
        lhs: Expr,
        /// the operator
        op: AssignOp,
        /// an intra-assignment delay or event control
        timing: Option<Timing>,
        /// the value
        rhs: Expr,
    },
    /// a nonblocking assignment
    NonBlocking {
        /// the target
        lhs: Expr,
        /// an intra-assignment delay or event control
        timing: Option<Timing>,
        /// the value
        rhs: Expr,
    },
    /// an expression statement: a subroutine call, `x++`, `void'(f())`, `obj.randomize() with {}`
    Expr(Expr),
    /// `if` / `else`
    If {
        /// `unique` / `unique0` / `priority`
        qual: Qualifier,
        /// the condition
        cond: Expr,
        /// the statement when the condition holds
        then_: Box<Stmt>,
        /// the statement otherwise
        else_: Option<Box<Stmt>>,
    },
    /// a case statement
    Case {
        /// `unique` / `unique0` / `priority`
        qual: Qualifier,
        /// the keyword
        kw: CaseKw,
        /// the expression
        expr: Expr,
        /// how the items match
        mode: CaseMode,
        /// its items
        items: Vec<CaseItem>,
    },
    /// a `for` loop
    For {
        /// the initializations
        init: Vec<ForInit>,
        /// the condition
        cond: Option<Expr>,
        /// the step statements
        step: Vec<Stmt>,
        /// its body
        body: Box<Stmt>,
    },
    /// a `foreach` loop
    Foreach {
        /// the array
        array: Expr,
        /// the loop variables per dimension (None: a skipped dimension)
        vars: Vec<Option<String>>,
        /// its body
        body: Box<Stmt>,
    },
    /// a `while` loop
    While {
        /// the condition
        cond: Expr,
        /// its body
        body: Box<Stmt>,
    },
    /// a `do ... while` loop
    DoWhile {
        /// its body
        body: Box<Stmt>,
        /// the condition
        cond: Expr,
    },
    /// a `repeat` loop
    Repeat {
        /// the number of iterations
        count: Expr,
        /// its body
        body: Box<Stmt>,
    },
    /// a `forever` loop
    Forever(Box<Stmt>),
    /// a statement with a delay or event control (`#d s`, `@(e) s`)
    Timed {
        /// the delay or event control
        timing: Timing,
        /// its body
        body: Box<Stmt>,
    },
    /// `wait (cond) stmt`
    Wait {
        /// the condition
        cond: Expr,
        /// its body
        body: Box<Stmt>,
    },
    /// `wait fork`
    WaitFork,
    /// `wait_order (a, b) action`
    WaitOrder {
        /// the events in order
        events: Vec<Expr>,
        /// what runs when they come in order, or not
        action: Box<ActionBlock>,
    },
    /// `-> e` / `->> [timing] e`
    Trigger {
        /// `->>`
        nonblocking: bool,
        /// the delay or event control of `->>`
        timing: Option<Timing>,
        /// the event
        target: Expr,
    },
    /// `disable name`
    Disable(Expr),
    /// `disable fork`
    DisableFork,
    /// `assign` / `deassign` / `force` / `release` (rhs None for the latter two)
    ProcCont {
        /// the keyword
        kw: Kw,
        /// the target
        lhs: Expr,
        /// the value
        rhs: Option<Expr>,
    },
    /// `return [e]`
    Return(Option<Expr>),
    /// `break`
    Break,
    /// `continue`
    Continue,
    /// `randcase`: (weight, statement)
    RandCase(Vec<(Expr, Stmt)>),
    /// `randsequence`
    RandSequence {
        /// the start production (None: the first)
        start: Option<String>,
        /// the productions
        prods: Vec<Production>,
    },
    /// immediate, deferred or concurrent assertion statement
    Assertion(Box<Assertion>),
    /// `expect (property) action`
    Expect {
        /// the property
        prop: Prop,
        /// what runs when it holds or fails
        action: Box<ActionBlock>,
    },
    // (a clocking drive `cb.x <= ##2 v;` is a NonBlocking with timing Cycle)
    /// a statement that is only a declaration-like item in a statement position (`let`, a
    /// checker instance, IEEE 1800-2017 17.3)
    Item(Box<Item>),
}

/// An item of a case statement.
#[derive(Clone, Debug)]
pub struct CaseItem {
    /// empty: `default` (and no pattern); ranges only with `inside`
    pub labels: Vec<ValueRange>,
    /// `case ... matches`: the pattern and its `&&& guard`
    pub pattern: Option<Pattern>,
    /// the guard (`&&& e`)
    pub guard: Option<Expr>,
    /// its body
    pub body: Stmt,
    /// where it starts
    pub loc: Loc,
}

/// An initialization of a `for` loop.
#[derive(Clone, Debug)]
pub enum ForInit {
    /// `int i = 0` (the type given, or inherited from the previous one in the list)
    Decl {
        /// `var` written
        var: bool,
        /// its type
        ty: Option<DataType>,
        /// its name
        name: String,
        /// its initial value
        init: Expr,
        /// where it starts
        loc: Loc,
    },
    /// an assignment
    Assign(Stmt),
}

/// An edge in an event control or timing check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// `posedge`
    Pos,
    /// `negedge`
    Neg,
    /// `edge` (with optional descriptors in timing checks)
    Both,
}

/// An event expression: `[edge] expr [iff cond]`.
#[derive(Clone, Debug)]
pub struct EventExpr {
    /// the edge (None: any change)
    pub edge: Option<Edge>,
    /// the expression
    pub expr: Expr,
    /// the `iff` condition
    pub iff: Option<Expr>,
    /// where it starts
    pub loc: Loc,
}

/// An event control.
#[derive(Clone, Debug)]
pub enum EventCtl {
    /// `@*`, `@(*)`
    Star,
    /// `@name`, `@a.b`, `@(list)` with `or` / `,`
    List(Vec<EventExpr>),
    /// `@(sequence_instance)` and other forms kept as one expression
    Expr(Expr),
}

/// A delay or event control on a statement or an assignment.
#[derive(Clone, Debug)]
pub enum Timing {
    /// `#d`
    Delay(Delay),
    /// `@(...)`
    Event(EventCtl),
    /// `##n`, `##[a:b]` (cycle delay)
    Cycle(Expr),
    /// intra-assignment `repeat (n) @(ev)`
    Repeat(Expr, EventCtl),
}

/// The pass and fail statements of an assertion or `wait_order`.
#[derive(Clone, Debug)]
pub struct ActionBlock {
    /// the statement when it holds (None: `;`)
    pub pass: Option<Stmt>,
    /// the `else` statement
    pub fail: Option<Stmt>,
}

/// The kind of an assertion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssertKind {
    /// `assert`
    Assert,
    /// `assume`
    Assume,
    /// `cover`
    Cover,
    /// `restrict`
    Restrict,
}

/// What an assertion checks.
#[derive(Clone, Debug)]
pub enum AssertBody {
    /// immediate: `assert (e)`; deferred: `assert #0 (e)` / `assert final (e)`
    Immediate {
        /// `#0` / `final` (None: immediate)
        deferred: Option<Deferral>,
        /// the expression
        expr: Expr,
    },
    /// `assert property (p)`
    Property(Prop),
    /// `cover sequence (s)`
    Sequence(Prop),
}

/// When a deferred assertion reports (IEEE 1800-2017 16.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deferral {
    /// `#0`: in the Reactive region
    Zero,
    /// `final`: in the Postponed region
    Final,
}

/// An assertion (immediate, deferred or concurrent).
#[derive(Clone, Debug)]
pub struct Assertion {
    /// its label (`name:`)
    pub label: Option<String>,
    /// its kind
    pub kind: AssertKind,
    /// its body
    pub body: AssertBody,
    /// its action block
    pub action: ActionBlock,
    /// where it starts
    pub loc: Loc,
}

/// A production of a `randsequence`.
#[derive(Clone, Debug)]
pub struct Production {
    /// the return type
    pub ret: Option<DataType>,
    /// its name
    pub name: String,
    /// its ports
    pub ports: Option<Vec<TfPort>>,
    /// alternatives separated by `|`: items and an optional `:= weight`
    pub rules: Vec<(Vec<ProdItem>, Option<Expr>)>,
    /// where it starts
    pub loc: Loc,
}

/// An item of a production rule.
#[derive(Clone, Debug)]
pub enum ProdItem {
    /// a production name with arguments
    Call(String, Vec<Arg>),
    /// `{ code }`
    Code(Vec<Item>, Vec<Stmt>),
    /// `if (c) a else b`
    If {
        /// the condition
        cond: Expr,
        /// the item when the condition holds
        then_: Box<ProdItem>,
        /// the item otherwise
        else_: Option<Box<ProdItem>>,
    },
    /// `repeat (n) a`
    Repeat {
        /// the number of repetitions
        count: Expr,
        /// the item
        item: Box<ProdItem>,
    },
    /// `case (e) ... endcase`
    Case {
        /// the expression
        expr: Expr,
        /// the arms: (labels, item)
        items: Vec<(Vec<Expr>, ProdItem)>,
    },
    /// `rand join [(e)] a b c`
    RandJoin {
        /// the weight expression of `rand join (w)`
        weight: Option<Expr>,
        /// the items run
        items: Vec<ProdItem>,
    },
}

// ---------------------------------------------------------------- expressions

/// A unary operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    /// `+`
    Plus,
    /// `-`
    Neg,
    /// `~`
    Not,
    /// `!`
    LNot,
    /// `&`
    RedAnd,
    /// `|`
    RedOr,
    /// `^`
    RedXor,
    /// `~&`
    RedNand,
    /// `~|`
    RedNor,
    /// `~^`
    RedXnor,
}

/// A binary operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    /// `+`
    Add,
    /// `-`
    Sub,
    /// `*`
    Mul,
    /// `/`
    Div,
    /// `%`
    Mod,
    /// `**`
    Pow,
    /// `&`
    And,
    /// `|`
    Or,
    /// `^`
    Xor,
    /// `~^` / `^~`
    Xnor,
    /// `&&`
    LAnd,
    /// `||`
    LOr,
    /// `->`
    LImpl,
    /// `<->`
    LEquiv,
    /// `==`
    Eq,
    /// `!=`
    Ne,
    /// `===`
    CaseEq,
    /// `!==`
    CaseNe,
    /// `==?`
    WildEq,
    /// `!=?`
    WildNe,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,
    /// `<<`
    Shl,
    /// `>>`
    Shr,
    /// `<<<`
    AShl,
    /// `>>>`
    AShr,
}

/// The kind of a part-select.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangeKind {
    /// `[a:b]`
    Colon,
    /// `[a+:w]`
    Plus,
    /// `[a-:w]`
    Minus,
}

/// An argument of a call.
#[derive(Clone, Debug)]
pub enum Arg {
    /// a positional argument (None: empty, `f(a, , b)`)
    Pos(Option<Expr>),
    /// `.name(e)` / `.name()`
    Named(String, Option<Expr>),
}

/// A value or a range of values (`inside`, `dist`, case items, bins).
#[derive(Clone, Debug)]
pub enum ValueRange {
    /// a single value
    Value(Expr),
    /// `[lo:hi]` (a `$` bound is Expr::Dollar); 1800-2023 tolerance forms are not parsed
    Range(Expr, Expr),
}

/// An item of a `dist` list.
#[derive(Clone, Debug)]
pub struct DistItem {
    /// the value or range
    pub range: ValueRange,
    /// `:=` (false) / `:/` (true) and the weight; None: weight 1
    pub weight: Option<(bool, Expr)>,
}

/// The items of an assignment pattern.
#[derive(Clone, Debug)]
pub enum PatternItems {
    /// `'{a, b}`
    Positional(Vec<Expr>),
    /// `'{name: v, int: v, default: v, 3: v}`: keys as expressions (a type key is
    /// `Expr::Type`, `default` is `Expr::Default`)
    Keyed(Vec<(Expr, Expr)>),
    /// `'{n{a, b}}`
    Repl(Box<Expr>, Vec<Expr>),
}

/// What a cast `T'(e)` casts to.
#[derive(Clone, Debug)]
pub enum CastTarget {
    /// a type
    Type(Box<DataType>),
    /// `8'(e)`, `(W+1)'(e)`
    Size(Box<Expr>),
    /// `signed'(e)`
    Signed,
    /// `unsigned'(e)`
    Unsigned,
    /// `const'(e)`
    Const,
}

/// A pattern in `case ... matches` / `if (e matches p)`.
#[derive(Clone, Debug)]
pub enum Pattern {
    /// `.name` (binds a variable)
    Var(String),
    /// `.*`
    Wild,
    /// a constant expression
    Expr(Expr),
    /// `tagged Name [pattern]`
    Tagged(String, Option<Box<Pattern>>),
    /// `'{p, q}` / `'{name: p}`
    List(Vec<(Option<String>, Pattern)>),
}

/// An expression.
#[derive(Clone, Debug)]
pub struct Expr {
    /// its kind
    pub kind: ExprKind,
    /// where it starts
    pub loc: Loc,
}

/// The kind of an expression.
#[derive(Clone, Debug)]
pub enum ExprKind {
    /// a number literal
    Num(Number),
    /// a real literal
    Real(f64),
    /// time literal: value, unit (power of ten of seconds)
    Time(f64, i32),
    /// a string literal
    Str(String),
    /// `null`
    Null,
    /// `this`
    This,
    /// `super`
    Super,
    /// `$` (queue end, open range bound)
    Dollar,
    /// `1step`
    Step,
    /// `default` as a pattern key
    Default,
    /// a simple name
    Ident(String),
    /// `p::x`, `$unit::x`, `C#(T)::x`, `local::x`
    Scoped(Box<Name>),
    /// `$root`
    Root,
    /// `a.b`: a hierarchical step or a member
    Member(Box<Expr>, String),
    /// `a[i]`
    Index(Box<Expr>, Box<Expr>),
    /// `a[l:r]`, `a[b+:w]`, `a[b-:w]`
    Range(Box<Expr>, RangeKind, Box<Expr>, Box<Expr>),
    /// `f(args)`, `a.b.f(args)`, `p::f(args)`, `x.m() with (e)`, `arr.find(x) with (x > 1)`,
    /// a call without parentheses has `parens: false`
    Call {
        /// the callee
        func: Box<Expr>,
        /// the arguments
        args: Vec<Arg>,
        /// written with parentheses
        parens: bool,
        /// the `with` clause
        with_: Option<Box<With>>,
    },
    /// a system function or task call (`$name(args)`)
    SysCall {
        /// its name
        name: String,
        /// the arguments
        args: Vec<Arg>,
        /// written with parentheses
        parens: bool,
    },
    /// a unary operation
    Unary(UnOp, Box<Expr>),
    /// a binary operation
    Binary(BinOp, Box<Expr>, Box<Expr>),
    /// `c ? a : b`
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    /// `++x` / `x--` (prefix, op '+' or '-')
    IncDec {
        /// written before the operand
        prefix: bool,
        /// `++` (else `--`)
        inc: bool,
        /// the operand
        e: Box<Expr>,
    },
    /// an assignment in an expression `(a = b)`, `(a += 1)`
    Assign(AssignOp, Box<Expr>, Box<Expr>),
    /// `e inside {ranges}`
    Inside(Box<Expr>, Vec<ValueRange>),
    /// `e dist {items}` (constraints)
    Dist(Box<Expr>, Vec<DistItem>),
    /// `e matches pattern` (in a condition), followed by `&&& guards`
    Matches(Box<Expr>, Box<Pattern>),
    /// `a &&& b` in a condition
    TripleAnd(Box<Expr>, Box<Expr>),
    /// `{a, b}`
    Concat(Vec<Expr>),
    /// `{n{a, b}}`
    Repl(Box<Expr>, Vec<Expr>),
    /// `{<< [slice] {items}}`: left (`<<`) or right, the slice (expression or type), the items
    /// with optional `with [range]`
    Stream {
        /// `<<` (else `>>`)
        left: bool,
        /// the slice size: an expression or a type
        slice: Option<Box<Expr>>,
        /// the items, each with its `with [range]`
        items: Vec<(Expr, Option<Box<Expr>>)>,
    },
    /// `'{...}` (ty None) or `T'{...}`
    Pattern {
        /// the type (`T'{...}`)
        ty: Option<Box<DataType>>,
        /// its items
        items: PatternItems,
    },
    /// a cast `T'(e)`
    Cast(CastTarget, Box<Expr>),
    /// min:typ:max
    MinTypMax(Box<Expr>, Box<Expr>, Box<Expr>),
    /// `tagged Name [expr]`
    Tagged(String, Option<Box<Expr>>),
    /// `new`, `new(args)`, `new[n]`, `new[n](init)`, `new obj` (copy)
    New {
        /// `new[n]`: the size
        size: Option<Box<Expr>>,
        /// the constructor arguments (None: no parentheses)
        args: Option<Vec<Arg>>,
        /// `new obj`: the object copied
        copy: Option<Box<Expr>>,
    },
    /// `C::new`, `C::new(args)`: a constructor call of a named class type
    TypedNew {
        /// the class
        class: Box<Name>,
        /// the constructor arguments (None: no parentheses)
        args: Option<Vec<Arg>>,
    },
    /// a data type where an expression may be one (`$bits(T)`, parameter values, `type(T)`)
    Type(Box<DataType>),
    /// a property/sequence expression in an expression position (assertion arguments)
    Prop(Box<Prop>),
    /// a clocking or edge event as an argument: of a sampled value function (`$rose(a,
    /// @(posedge clk))`, IEEE 1800-2017 16.9.3), of a property or checker instance (`posedge
    /// clk`, 16.8, 17.3)
    EventArg(Box<EventCtl>),
}

/// The `with` clause of an array method or `randomize`.
#[derive(Clone, Debug)]
pub enum With {
    /// `with (expr)`
    Expr(Expr),
    /// `with { constraints }` (randomize), optional identifier list `with (a, b) {...}`
    Constraint(Option<Vec<String>>, Vec<ConstraintItem>),
}

impl Expr {
    /// An expression of `kind` at `loc`.
    pub fn new(kind: ExprKind, loc: Loc) -> Expr {
        Expr { kind, loc }
    }
}

// ---------------------------------------------------------------- assertions

/// A property or sequence expression (IEEE 1800 16.7-16.12; one tree for both).
#[derive(Clone, Debug)]
pub enum Prop {
    /// a boolean expression (or a sequence or property instance)
    Expr(Expr),
    /// `(seq, v = e, w++)`: a sequence with match items
    MatchItems(Box<Prop>, Vec<Expr>),
    /// `a ##n b`, `##[1:3] b` (lhs None)
    Delay(Option<Box<Prop>>, CycleRange, Box<Prop>),
    /// `a[*n]`, `a[=n]`, `a[->n]`, `a[*]`, `a[+]`
    Repeat(Box<Prop>, RepeatKind, Option<CycleRange>),
    /// a binary sequence or property operation
    Binary(PropOp, Box<Prop>, Box<Prop>),
    /// `not p`
    Not(Box<Prop>),
    /// `strong(s)` / `weak(s)`
    Strength(bool, Box<Prop>),
    /// `nexttime`, `s_nexttime`, `always`, `s_always`, `eventually`, `s_eventually` with an
    /// optional count/range
    Unary(Kw, Option<CycleRange>, Box<Prop>),
    /// `first_match(s, items)`
    FirstMatch(Box<Prop>, Vec<Expr>),
    /// `accept_on (e) p` & co.
    Abort(Kw, Expr, Box<Prop>),
    /// `if (e) p [else q]`
    If(Expr, Box<Prop>, Option<Box<Prop>>),
    /// `case (e) ...: p ... endcase`
    Case(Expr, Vec<(Vec<Expr>, Prop)>),
    /// `@(ev) p`
    Clocked(EventCtl, Box<Prop>),
    /// `disable iff (e) p`
    DisableIff(Expr, Box<Prop>),
}

/// A binary sequence or property operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropOp {
    /// `and`
    And,
    /// `or`
    Or,
    /// `intersect`
    Intersect,
    /// `within`
    Within,
    /// `throughout`
    Throughout,
    /// `|->`
    ImplOverlap,
    /// `|=>`
    ImplNext,
    /// `#-#`
    FollowOverlap,
    /// `#=#`
    FollowNext,
    /// `implies`
    Implies,
    /// `iff`
    Iff,
    /// `until`
    Until,
    /// `s_until`
    SUntil,
    /// `until_with`
    UntilWith,
    /// `s_until_with`
    SUntilWith,
}

/// The kind of a sequence repetition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepeatKind {
    /// `[*]`
    Consecutive,
    /// `[=]`
    NonConsecutive,
    /// `[->]`
    Goto,
    /// `[+]` (one or more)
    Plus,
}

/// `n`, `[a:b]`, `[a:$]`, `[*]` (zero or more), `[+]`
#[derive(Clone, Debug)]
pub enum CycleRange {
    /// a single count
    One(Expr),
    /// `[a:b]`
    Range(Expr, Expr),
}

/// A property declaration.
#[derive(Clone, Debug)]
pub struct PropertyDecl {
    /// its name
    pub name: String,
    /// its ports
    pub ports: Vec<TfPort>,
    /// its local declarations
    pub decls: Vec<Item>,
    /// the property
    pub prop: Prop,
    /// where it starts
    pub loc: Loc,
}

/// A sequence declaration.
#[derive(Clone, Debug)]
pub struct SequenceDecl {
    /// its name
    pub name: String,
    /// its ports
    pub ports: Vec<TfPort>,
    /// its local declarations
    pub decls: Vec<Item>,
    /// the sequence
    pub seq: Prop,
    /// where it starts
    pub loc: Loc,
}

/// A `let` declaration.
#[derive(Clone, Debug)]
pub struct LetDecl {
    /// its name
    pub name: String,
    /// its ports
    pub ports: Vec<TfPort>,
    /// the expression
    pub expr: Expr,
    /// where it starts
    pub loc: Loc,
}

// ---------------------------------------------------------------- clocking

/// A clocking block.
#[derive(Clone, Debug)]
pub struct ClockingDecl {
    /// `default` / `global`
    pub kind: Option<Kw>,
    /// its name
    pub name: Option<String>,
    /// the clocking event
    pub event: EventCtl,
    /// its items
    pub items: Vec<ClockingItem>,
    /// where it starts
    pub loc: Loc,
}

/// An input or output skew of a clocking block.
#[derive(Clone, Debug)]
pub struct Skew {
    /// the edge (`posedge`, ...)
    pub edge: Option<Edge>,
    /// the delay
    pub delay: Option<Expr>,
}

/// An item of a clocking block.
#[derive(Clone, Debug)]
pub enum ClockingItem {
    /// `default input #1 output #2;`
    Default {
        /// the default input skew
        input: Option<Skew>,
        /// the default output skew
        output: Option<Skew>,
    },
    /// `input #1 a, b = top.x;` (dir Input / Output / Inout; skews for input and output)
    Signals {
        /// the direction
        dir: Dir,
        /// the input skew
        input: Option<Skew>,
        /// the output skew
        output: Option<Skew>,
        /// the signals: (name, `= expr`)
        names: Vec<(String, Option<Expr>)>,
    },
    /// another item (a property, sequence, let)
    Item(Item),
}

// ---------------------------------------------------------------- classes

/// A class or interface class.
#[derive(Clone, Debug)]
pub struct ClassDecl {
    /// `virtual class`
    pub virtual_: bool,
    /// `interface class`
    pub interface: bool,
    /// `static` / `automatic` (None: not given)
    pub lifetime: Option<Lifetime>,
    /// its name
    pub name: String,
    /// its parameters
    pub params: Option<Vec<ParamDecl>>,
    /// `extends Base #(..) (args)`
    pub extends: Option<(Name, Option<Vec<Arg>>)>,
    /// `implements I, J`
    pub implements: Vec<Name>,
    /// its items
    pub items: Vec<ClassItem>,
    /// where it starts
    pub loc: Loc,
}

/// An item of a class.
#[derive(Clone, Debug)]
pub enum ClassItem {
    /// a property with its qualifiers (rand, randc, static, local, protected, const)
    Property {
        /// the qualifiers
        quals: Vec<Kw>,
        /// the declaration
        decl: Item,
    },
    /// a method
    Method(Box<Subroutine>),
    /// a constraint
    Constraint(Box<ConstraintDecl>),
    /// another item (typedef, parameter, class, covergroup, ...)
    Item(Item),
}

/// A constraint block (also a prototype or an out-of-class body).
#[derive(Clone, Debug)]
pub struct ConstraintDecl {
    /// `static constraint`
    pub static_: bool,
    /// `extern` / `pure` prototype qualifiers
    pub quals: Vec<Kw>,
    /// possibly `C::name`
    pub name: Name,
    /// None: a prototype
    pub items: Option<Vec<ConstraintItem>>,
    /// where it starts
    pub loc: Loc,
}

/// An item of a constraint block.
#[derive(Clone, Debug)]
pub enum ConstraintItem {
    /// an expression that must hold
    Expr {
        /// `soft`
        soft: bool,
        /// the expression
        expr: Expr,
    },
    /// `e -> constraint_set`
    Implies(Expr, Vec<ConstraintItem>),
    /// `if (e) {...} [else {...}]`
    If(Expr, Vec<ConstraintItem>, Option<Vec<ConstraintItem>>),
    /// `foreach (a[i, j]) {...}`
    Foreach(Expr, Vec<Option<String>>, Vec<ConstraintItem>),
    /// `solve a, b before c, d;`
    Solve(Vec<Expr>, Vec<Expr>),
    /// `unique {a, b};`
    Unique(Vec<ValueRange>),
    /// `disable soft x;`
    DisableSoft(Expr),
    /// a nested `{ ... }`
    Block(Vec<ConstraintItem>),
}

// ---------------------------------------------------------------- coverage

/// A covergroup.
#[derive(Clone, Debug)]
pub struct Covergroup {
    /// its name
    pub name: String,
    /// its ports
    pub ports: Vec<TfPort>,
    /// `@(ev)`, `@@(begin f)`, `with function sample(args)`
    pub event: Option<CoverEvent>,
    /// its items
    pub items: Vec<CoverItem>,
    /// `extends base` (1800-2023, accepted)
    pub extends: Option<String>,
    /// where it starts
    pub loc: Loc,
}

/// What samples a covergroup.
#[derive(Clone, Debug)]
pub enum CoverEvent {
    /// an event
    Event(EventCtl),
    /// `with function sample(ports)`
    Sample(Vec<TfPort>),
    /// `@@( begin f or end g )`: kept as an expression
    Block(Expr),
}

/// An item of a covergroup.
#[derive(Clone, Debug)]
pub enum CoverItem {
    /// `option.x = v;` / `type_option.x = v;`
    Option {
        /// `type_option` (else `option`)
        type_option: bool,
        /// its name
        name: String,
        /// its value
        value: Expr,
    },
    /// a coverpoint
    Coverpoint(Box<Coverpoint>),
    /// a cross
    Cross(Box<Cross>),
}

/// A coverpoint.
#[derive(Clone, Debug)]
pub struct Coverpoint {
    /// its type (`T name: coverpoint`)
    pub ty: Option<DataType>,
    /// its label (`name:`)
    pub label: Option<String>,
    /// the expression
    pub expr: Expr,
    /// the `iff` condition
    pub iff: Option<Expr>,
    /// its bins
    pub bins: Vec<BinsItem>,
    /// where it starts
    pub loc: Loc,
}

/// A cross of coverpoints.
#[derive(Clone, Debug)]
pub struct Cross {
    /// its label (`name:`)
    pub label: Option<String>,
    /// the coverpoints (or variables) crossed
    pub items: Vec<Expr>,
    /// the `iff` condition
    pub iff: Option<Expr>,
    /// its bins
    pub bins: Vec<BinsItem>,
    /// where it starts
    pub loc: Loc,
}

/// One step of a cover bin transition: the values, and the repetition after them
/// (`[*n]`, `[->n]`, `[=n]`).
#[derive(Debug, Clone)]
pub struct TransItem {
    /// the values
    pub values: Vec<ValueRange>,
    /// the repetition
    pub repeat: Option<(RepeatKind, CycleRange)>,
}

/// The values of a bins declaration.
#[derive(Clone, Debug)]
pub enum BinsValues {
    /// value ranges
    Ranges(Vec<ValueRange>),
    /// `with (e)` / a set expression
    Expr(Expr),
    /// `default`
    Default,
    /// `default sequence`
    DefaultSequence,
    /// `(1 => 2 => 3[*2]), (...)`: transitions, each a list of (ranges, repetition)
    Trans(Vec<Vec<TransItem>>),
    /// cross bins: `binsof(a) intersect {...} && ...`
    Select(Expr),
}

/// A bins declaration (or an option) of a coverpoint or cross.
#[derive(Clone, Debug)]
pub struct BinsItem {
    /// `bins` / `illegal_bins` / `ignore_bins`, or an option (`option.x = v` in a coverpoint)
    pub kind: Option<Kw>,
    /// `wildcard`
    pub wildcard: bool,
    /// its name
    pub name: String,
    /// `name[]` (Some(None)) / `name[n]`
    pub array: Option<Option<Expr>>,
    /// its values
    pub values: BinsValues,
    /// the `with` filter
    pub with_: Option<Expr>,
    /// the `iff` condition
    pub iff: Option<Expr>,
    /// an option instead of a bin: `option.weight = 2;`
    pub option: Option<(String, Expr)>,
    /// where it starts
    pub loc: Loc,
}
