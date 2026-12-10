pub use crate::lexer::Number;

pub use crate::syntax::tree::Loc;

/// The time unit and precision of a module without `timescale or timeunit (powers of ten of
/// seconds): 1ns / 1ns (IEEE 1800-2017 3.14.2.3 leaves it to the tool)
pub const DEFAULT_TIMESCALE: (i32, i32) = (-9, -9);

/// A module, interface, program, package, UDP or the file scope (`$unit`), lowered.
#[derive(Debug, Clone)]
pub struct Module {
    /// its name
    pub name: String,
    /// `timescale in effect for this module: (unit, precision) as powers of ten of seconds
    pub timescale: Option<(i32, i32)>,
    /// `default_nettype in effect ("wire", "wand", ..., "none"); None: wire
    pub default_nettype: Option<String>,
    /// `unconnected_drive pull1 (true) / pull0 (false): unconnected input ports are pulled
    pub unconnected_drive: Option<bool>,
    /// the preprocessed file it is in
    pub file: String,
    /// where it is in the source
    pub line: Loc,
    /// Port names in header order.
    pub ports: Vec<String>,
    /// its items
    pub items: Vec<Item>,
    /// a user-defined primitive (`primitive ... endprimitive`): its table
    pub udp: Option<UdpDef>,
    /// names that are keywords of the keyword set in effect (an error in SystemVerilog; the
    /// lint check reports those that only IEEE 1800 reserves)
    pub keyword_names: Vec<(String, Loc)>,
    /// an `interface ... endinterface`
    pub interface: bool,
    /// interface ports (`bus_if.master b`, `bus_if b[4]`): (port name, interface name (empty
    /// for a generic `interface b`), the range of an array port, the modport)
    pub iface_ports: Vec<(String, String, Option<Range>, Option<String>)>,
    /// modport names of an interface
    pub modports: Vec<String>,
    /// a package (or the file scope, `$unit`) holding variables: elaborated once, not a
    /// top-level module
    pub package: bool,
    /// the module's (or package's) imports as written, seen after its own names
    pub imports: Vec<Import>,
    /// the imports of the file scope and `$unit` itself (as `$unit::*`), seen after those
    /// of the module
    pub unit_imports: Vec<Import>,
    /// a package's exports as written (`*::*`: package `*`)
    pub exports: Vec<Import>,
    /// a package: the simple names its source uses (what `export P::*` exports of the names
    /// a wildcard import provides, IEEE 1800-2017 26.6)
    pub refs: Vec<String>,
    /// a module with wildcard imports: the simple names it uses before declaring them (in
    /// its own scope, not in blocks, subroutines, classes or generate blocks), with the
    /// line of the first use (the wildcard import rules of 26.3)
    pub wild_uses: Vec<(String, Loc)>,
    /// a `program ... endprogram`
    pub program: bool,
    /// modules and programs declared inside this one (visible only here; those without
    /// ports are instantiated once, under their own name)
    pub nested: Vec<Module>,
    /// declared inside another module: names not found in it are looked up in the enclosing
    /// instance
    pub is_nested: bool,
}

/// An import or export: `P::x`, or `P::*` (`name` None).
#[derive(Debug, Clone, PartialEq)]
pub struct Import {
    /// the package
    pub package: String,
    /// its name
    pub name: Option<String>,
    /// where it is in the source
    pub line: Loc,
}

impl std::fmt::Display for Import {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}::{}", self.package, self.name.as_deref().unwrap_or("*"))
    }
}

/// A UDP table. Each row: input symbols ("0", "1", "x", "?", "b", "r", "f", "p", "n", "*" or an
/// edge like "(01)"), the current-state symbol for sequential UDPs, and the output ("0", "1",
/// "x", "-").
#[derive(Debug, Clone)]
pub struct UdpDef {
    /// a sequential UDP (it has a state)
    pub sequential: bool,
    /// the rows: (input symbols, current-state symbol, output symbol)
    pub rows: Vec<(Vec<String>, Option<String>, String)>,
    /// `initial q = <value>;`
    pub init: Option<Expr>,
}

/// A port direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    /// `input`
    Input,
    /// `output`
    Output,
    /// `inout`
    Inout,
}

/// The net type of a net declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NetType {
    /// `wire` / `tri`
    #[default]
    Wire,
    /// `tri0`
    Tri0,
    /// `tri1`
    Tri1,
    /// `supply0`
    Supply0,
    /// `supply1`
    Supply1,
    /// `wand` / `triand`
    Wand,
    /// `wor` / `trior`
    Wor,
    /// `trireg`
    Trireg,
}

/// The kind of a declared signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetKind {
    /// a net
    Wire,
    /// a `reg` / `logic` variable
    Reg,
    /// an `integer`
    Integer,
    /// a `time`
    Time,
    /// a `genvar`
    Genvar,
    /// SV `int`, `byte`, `shortint`, `longint`, `bit` (treated as 4-state for now)
    Int(u32),
    /// `real` / `realtime`
    Real,
    /// named `event`
    Event,
    /// SystemVerilog `string` (a handle of an interned string)
    String,
    /// a `bit` variable
    Bit,
    /// a class handle (64 bits; `Decl::ty` names the class)
    Class,
}

/// A range `[msb:lsb]` (or `[left:right]`) as written.
pub type Range = (Expr, Expr);

/// One declared name of a declaration.
#[derive(Debug, Clone)]
pub struct Declarator {
    /// its name
    pub name: String,
    /// its unpacked dimensions
    pub dims: Vec<Range>,
    /// a queue or dynamic array (then `dims` is empty)
    pub heap: Option<HeapKind>,
    /// each element of the queue, dynamic or associative array `heap` is itself one of the
    /// first kind, whose elements are of the next, ... (`int a[string][$]`, `typedef int
    /// q_t[$]; q_t a[string];`)
    pub inner: Vec<HeapKind>,
    /// its initial value
    pub init: Option<Expr>,
    /// where it is in the source
    pub line: Loc,
}

/// A data type as written (IEEE 1800-2017 6.2), its expressions lowered and its names
/// not resolved: the compiler resolves it (`Compiler::resolve_dt`).
#[derive(Debug, Clone)]
pub struct DataType {
    /// its kind
    pub kind: TypeKind,
    /// `signed` / `unsigned` (None: not given)
    pub signed: Option<bool>,
    /// packed dimensions after the type, outermost first
    pub packed: Vec<Range>,
    /// where it is in the source
    pub line: Loc,
}

pub use crate::syntax::tree::{IntKw, Join, ProcKind, RealKw, UnOp};

impl DataType {
    /// A built-in integer type (`logic`, `int`, ...) with these packed dimensions.
    pub fn int(k: IntKw, signed: Option<bool>, packed: Vec<Range>, line: Loc) -> DataType {
        DataType { kind: TypeKind::Int(k), signed, packed, line }
    }

    /// `kind` alone.
    pub fn of(kind: TypeKind, line: Loc) -> DataType {
        DataType { kind, signed: None, packed: vec![], line }
    }
}

/// The kind of a data type.
#[derive(Debug, Clone)]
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
    Struct(std::rc::Rc<StructType>),
    /// an enum
    Enum(std::rc::Rc<EnumType>),
    /// a type name: a typedef, type parameter or class (`scope`: `p::T`, `C::T`)
    Named {
        /// the scope (`p` of `p::T`)
        scope: Option<String>,
        /// its name
        name: String,
    },
    /// `C #(args)::T`: typedef T of a specialization
    SpecMember {
        /// the class specialization
        class: ClassRef,
        /// its name
        name: String,
    },
    /// `C #(args)`, `p::C #(args)`: the specialization of parameterized class C with these
    /// parameter values (a type in `args` as written), made where the type is resolved
    Spec {
        /// the scope (`p` of `p::C`)
        scope: Option<String>,
        /// its name
        name: String,
        /// the arguments
        args: std::rc::Rc<Vec<Conn>>,
    },
    /// `virtual interface X` (a modport only restricts access)
    VirtualInterface(String),
    /// `port.T` (`typedef port.T name;`, IEEE 1800-2017 6.18): type T of the interface
    /// instance that interface port `port` connects
    IfaceMember {
        /// the interface port
        port: String,
        /// its name
        name: String,
    },
    /// `type(e)` of an expression (`type(data_type)` is that type)
    TypeOf(Box<Expr>),
}

/// A struct or union type.
#[derive(Debug, Clone)]
pub struct StructType {
    /// a union
    pub union: bool,
    /// a `tagged` union
    pub tagged: bool,
    /// `packed`
    pub packed: bool,
    /// its members
    pub members: Vec<StructMember>,
}

/// One member of a struct or union (each declarator of a member declaration is one).
#[derive(Debug, Clone)]
pub struct StructMember {
    /// its name
    pub name: String,
    /// its type
    pub ty: DataType,
    /// unpacked dimensions (a member array of an unpacked struct)
    pub dims: Vec<Range>,
    /// a queue, dynamic or associative array member of an unpacked struct (then `dims` is
    /// empty): its kinds, outermost first (`int m[string][$]`)
    pub heap: Vec<HeapKind>,
    /// the default value of a member of an unpacked struct (IEEE 1800-2017 7.2.2)
    pub default: Option<Expr>,
    /// declared `rand` (false) / `randc` (true), a member of an unpacked struct (IEEE
    /// 1800-2017 18.4)
    pub rand: Option<bool>,
    /// where it is in the source
    pub line: Loc,
}

/// An enum type.
#[derive(Debug, Clone)]
pub struct EnumType {
    /// None: `int`
    pub base: Option<DataType>,
    /// the names of the constants in order (`name[N]` expanded); the enum's identity
    pub names: std::rc::Rc<Vec<String>>,
    /// the constants, one per name: the compiler declares them in the scope that declares
    /// the type (`DataType::enums`, `LocalConst::Enum`)
    pub items: Vec<EnumItem>,
}

/// A constant of an enum type: its value as written (None: the previous one plus 1, the
/// first 0; the names `name[N]` makes after the first have none).
#[derive(Debug, Clone)]
pub struct EnumItem {
    /// its name
    pub name: String,
    /// its value
    pub value: Option<Expr>,
    /// where it is in the source
    pub line: Loc,
}

/// A constant declared in a class, subroutine or block, in declaration order: a parameter,
/// or the constants of an enum type a declaration there writes.
#[derive(Debug, Clone)]
pub enum LocalConst {
    /// a parameter
    Param(Box<ParamDecl>),
    /// an enum type, whose constants it declares
    Enum(std::rc::Rc<EnumType>),
}

impl DataType {
    /// The enum types written in this type (also in its struct members, not through type
    /// names): their constants belong to the scope that declares it.
    pub fn enums<'t>(&'t self, out: &mut Vec<&'t std::rc::Rc<EnumType>>) {
        match &self.kind {
            TypeKind::Enum(e) => {
                if let Some(b) = &e.base {
                    b.enums(out);
                }
                out.push(e);
            }
            TypeKind::Struct(s) => s.members.iter().for_each(|m| m.ty.enums(out)),
            _ => {}
        }
    }
}

impl DataType {
    /// `enums` as a list of their own.
    pub fn enums_vec(&self) -> Vec<std::rc::Rc<EnumType>> {
        let mut v = Vec::new();
        self.enums(&mut v);
        v.into_iter().cloned().collect()
    }
}

impl LocalConst {
    /// The parameter it is (an enum type's constants are shown with the type).
    pub fn param(&self) -> Option<&ParamDecl> {
        match self {
            LocalConst::Param(p) => Some(p),
            LocalConst::Enum(_) => None,
        }
    }

    /// The names it declares.
    pub fn names(&self) -> Vec<String> {
        match self {
            LocalConst::Param(p) => vec![p.name.clone()],
            LocalConst::Enum(e) => e.names.to_vec(),
        }
    }
}

impl Item {
    /// The names of the enum constants the declaration `self` writes, with their lines.
    pub fn enum_names(&self) -> Vec<(String, Loc)> {
        self.enums().iter().flat_map(|e| e.items.iter().map(|i| (i.name.clone(), i.line))).collect()
    }

    /// The enum types the declaration `self` writes (`DataType::enums`), in order.
    pub fn enums(&self) -> Vec<&std::rc::Rc<EnumType>> {
        let mut v = Vec::new();
        match self {
            Item::Typedef(t) => t.ty.enums(&mut v),
            Item::Decl(d) => d.ty.enums(&mut v),
            Item::Param(p) => {
                if let Some(t) = &p.ty {
                    t.enums(&mut v);
                }
            }
            Item::TypeParam { default: Some(t), .. } => t.enums(&mut v),
            Item::Subroutine(f) => {
                if let Some(t) = &f.ret {
                    t.enums(&mut v);
                }
            }
            _ => {}
        }
        v
    }
}

/// `typedef ty name dims;` (IEEE 1800-2017 6.18).
#[derive(Debug, Clone)]
pub struct Typedef {
    /// its name
    pub name: String,
    /// its type
    pub ty: DataType,
    /// unpacked dimensions, outermost first
    pub dims: Vec<Range>,
    /// a queue, dynamic or associative array type (then `dims` is empty), and the kinds of
    /// its elements' own (`typedef int q_t[$][$]`)
    pub heap: Vec<HeapKind>,
    /// a nettype (`nettype T name;`, IEEE 1800-2017 6.6.7): a declaration of its name is a
    /// net of type T; Some(whether it has a resolution function)
    pub nettype: Option<bool>,
    /// where it is in the source
    pub line: Loc,
}

/// The unpacked dimension of a queue or dynamic array (its only one).
#[derive(Debug, Clone)]
pub enum HeapKind {
    /// `[$]`, `[$:max]`
    Queue(Option<Expr>),
    /// `[]`
    Dynamic,
    /// `[key_type]` associative array, its key type as written; None: `[*]`
    Assoc(Option<std::rc::Rc<DataType>>),
}

/// A net or variable declaration (also of ports and properties).
#[derive(Debug, Clone)]
pub struct Decl {
    /// the port direction (None: not a port)
    pub dir: Option<Dir>,
    /// a net (not a variable): its net type
    pub is_net: bool,
    /// the net type
    pub net: NetType,
    /// true if the kind was given explicitly (e.g. `output reg`) vs. implied
    pub explicit_kind: bool,
    /// `wire real`: a real-valued net
    pub real_net: bool,
    /// drive strength of a net declaration assignment (`wire (weak1, weak0) w = e;`)
    pub strength: Option<(u8, u8)>,
    /// net delay (`wire #5 w = e;`)
    pub delay: Option<Expr>,
    /// the range is written in the declaration (not that of a named type)
    pub range_written: bool,
    /// the data type as written (the compiler resolves it: kind, sign, ranges, layout)
    pub ty: std::rc::Rc<DataType>,
    /// `genvar` names (no type)
    pub genvar: bool,
    /// the names declared
    pub names: Vec<Declarator>,
    /// declared `automatic` in a block: each activation (each instance of a fork branch) has
    /// its own copy
    pub automatic: bool,
    /// declared `static` in a block: its initializer applied once, before the processes start
    /// (in a subroutine: one variable for all calls)
    pub static_: bool,
    /// a `const` variable: only its initializer writes it
    pub konst: bool,
    /// a net that takes one driver only (`uwire`, a user-defined nettype without a resolution
    /// function)
    pub single: bool,
    /// an `interconnect` net: only port connections use it
    pub interconnect: bool,
    /// where it is in the source
    pub line: Loc,
}

impl Decl {
    /// A variable of type `ty` (declared by the lowering or the compiler, not in the source).
    pub fn var(ty: DataType, names: Vec<Declarator>, automatic: bool, line: Loc) -> Decl {
        Decl {
            dir: None,
            is_net: false,
            net: NetType::Wire,
            explicit_kind: true,
            real_net: false,
            strength: None,
            delay: None,
            range_written: false,
            ty: std::rc::Rc::new(ty),
            genvar: false,
            names,
            automatic,
            static_: false,
            konst: false,
            single: false,
            interconnect: false,
            line,
        }
    }
}

/// A value parameter.
#[derive(Debug, Clone)]
pub struct ParamDecl {
    /// a `localparam` (or a parameter that cannot be overridden)
    pub local: bool,
    /// a `specparam` (not allowed in parameter values and generate conditions)
    pub spec: bool,
    /// a signed value without a type of its own (`parameter signed P = v`)
    pub signed: bool,
    /// the declared data type as written; None: the value's type (IEEE 1800-2017 6.20.2)
    pub ty: Option<DataType>,
    /// the unpacked dimensions of an array parameter's declarator (the type's own follow)
    pub unpacked: Vec<Range>,
    /// its name
    pub name: String,
    /// None: a parameter port without a default, which every instance must override
    pub value: Option<Expr>,
    /// where it is in the source
    pub line: Loc,
}

/// A class as an expression or type names it: `C`, `P::C`, a type parameter or typedef
/// `T` (`name`), and `C #(args)` with its parameter values as written (`args`: the
/// compiler makes the specialization where the name is used), then typedefs of the
/// class naming classes (`path`: `C #(args)::T`).
#[derive(Debug, Clone)]
pub struct ClassRef {
    /// its name
    pub name: String,
    /// the arguments
    pub args: Option<std::rc::Rc<Vec<Conn>>>,
    /// typedefs of the class taken in turn (`C #(..)::T::U`)
    pub path: Vec<String>,
}

/// A specialization named in a module, package or class (`Item::SpecUse`), with the
/// typedefs of the blocks and subroutines around it (its arguments may name them).
#[derive(Debug, Clone)]
pub struct SpecUse {
    /// the class
    pub class: ClassRef,
    /// the typedefs around it
    pub typedefs: Vec<std::rc::Rc<Typedef>>,
}

impl ClassRef {
    /// The class `name` without parameter values.
    pub fn named(name: impl Into<String>) -> ClassRef {
        ClassRef { name: name.into(), args: None, path: vec![] }
    }
}

impl std::fmt::Display for ClassRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.name)?;
        if self.args.is_some() {
            write!(f, " #(..)")?;
        }
        self.path.iter().try_for_each(|p| write!(f, "::{p}"))
    }
}

/// A parameter value or port connection of an instance.
#[derive(Debug, Clone)]
pub enum Conn {
    /// by position (None: empty)
    Positional(Option<Expr>),
    /// `.name(e)` / `.name()`
    Named(String, Option<Expr>),
    /// SV `.*`
    Wildcard,
}

/// One instance of an `Item::Instances`.
#[derive(Debug, Clone)]
pub struct Instance {
    /// its name
    pub name: String,
    /// its unpacked dimensions
    pub dims: Vec<Range>,
    /// its port connections
    pub conns: Vec<Conn>,
    /// where it is in the source
    pub line: Loc,
}

/// A function or task.
#[derive(Debug, Clone)]
pub struct SubroutineDecl {
    /// its name
    pub name: String,
    /// a task (else a function)
    pub is_task: bool,
    /// automatic (else static)
    pub automatic: bool,
    /// the type of the result as written (None: a task or a void function)
    pub ret: Option<DataType>,
    /// ports in order + local declarations
    pub decls: Vec<Decl>,
    /// the `ref` ports (declared `Inout`: copied in and out, IEEE 1800-2017 13.5.2; the
    /// compiler rejects the calls where that differs from passing a reference)
    pub refs: Vec<String>,
    /// ports declared without a range that a later declaration gives one (`input a;
    /// reg [3:0] a;`): the line of that declaration (the reference warns about them)
    pub scalar_vec_ports: Vec<(String, Loc)>,
    /// the port and type declarations as written, when `decls` merged some (for the checks
    /// of names declared twice); empty: `decls` are as written
    pub decls_written: Vec<Decl>,
    /// parameters and enum types declared in the subroutine (local to it), in order
    pub params: Vec<LocalConst>,
    /// typedefs declared in the subroutine
    pub typedefs: Vec<std::rc::Rc<Typedef>>,
    /// its body
    pub body: Stmt,
    /// where it is in the source
    pub line: Loc,
}


/// An imported DPI-C subroutine (IEEE 1800-2017 35.5), its prototype as the C function
/// sees it.
#[derive(Debug, Clone)]
pub struct ForeignImport {
    /// the C name (`c_name =`, else the subroutine's name)
    pub c_name: String,
    /// a task (else a function)
    pub is_task: bool,
    /// `pure`
    pub pure: bool,
    /// `context`
    pub context: bool,
    /// its formal arguments in order
    pub ports: Vec<ForeignPort>,
    /// a function's result (its name: the function's); None: a task or a void function
    pub ret: Option<ForeignPort>,
    /// where the import is
    pub line: Loc,
}

/// A subroutine exported to foreign code (`export "DPI-C" [c_name =] function f;`).
#[derive(Debug, Clone)]
pub struct ForeignExport {
    /// the C name (`c_name =`, else the subroutine's name)
    pub c_name: String,
    /// the subroutine's name
    pub name: String,
    /// a task (else a function)
    pub is_task: bool,
    /// where the export is
    pub line: Loc,
}

/// A formal argument (or the result) of an imported DPI-C subroutine.
#[derive(Debug, Clone)]
pub struct ForeignPort {
    /// its name
    pub name: String,
    /// its direction (the result: output)
    pub dir: Dir,
    /// its type as written (`chandle` and `shortreal` kept)
    pub ty: std::rc::Rc<DataType>,
    /// with unpacked dimensions
    pub unpacked: bool,
    /// an open array (35.5.6.1): its number of open unpacked dimensions (`[]`), else 0
    pub open: u32,
}

/// An item of a module (also of a generate block or package).
#[derive(Debug, Clone)]
pub enum Item {
    /// a net or variable declaration
    Decl(Decl),
    /// a value parameter
    Param(Box<ParamDecl>),
    /// `parameter type T = logic [7:0];` (`default` None: no default type)
    TypeParam {
        /// a `localparam`
        local: bool,
        /// its name
        name: String,
        /// its default value
        default: Option<std::rc::Rc<DataType>>,
        /// where it is in the source
        line: Loc,
    },
    /// a `specify` path delay: `(a, b *> q) = (rise, fall);` (conditions and edges ignored)
    /// `parallel`: a `=>` path between two whole terminals (the same width, 30.4.5)
    SpecPath {
        /// the sources
        srcs: Vec<String>,
        /// the destinations
        dsts: Vec<String>,
        /// the delay
        delay: Expr,
        /// a parallel path (see above)
        parallel: bool,
        /// where it is in the source
        line: Loc,
    },
    /// `defparam a.b.P = value;` (the target path includes the parameter name)
    Defparam {
        /// the parameter's path
        target: Vec<String>,
        /// its value
        value: Expr,
        /// where it is in the source
        line: Loc,
    },
    /// a continuous assignment
    ContAssign {
        /// the delay
        delay: Option<Expr>,
        /// the target
        lhs: Expr,
        /// the value
        rhs: Expr,
        /// drive strength (strength0, strength1), levels 0 (highz) .. 7 (supply)
        strength: Option<(u8, u8)>,
        /// where it is in the source
        line: Loc,
    },
    /// an initial / always / final block
    Process {
        /// its kind
        kind: ProcKind,
        /// its body
        body: Stmt,
        /// where it is in the source
        line: Loc,
    },
    /// module, interface or program instances
    Instances {
        /// the module name
        module: String,
        /// its parameters
        params: Vec<Conn>,
        /// the instances
        insts: Vec<Instance>,
        /// where it is in the source
        line: Loc,
    },
    /// a function or task
    Subroutine(Box<SubroutineDecl>),
    /// `export "DPI-C" function f;`: f callable from foreign code (IEEE 1800-2017 35.7)
    DpiExport(ForeignExport),
    /// a class
    Class(std::rc::Rc<ClassDecl>),
    /// a specialization `C #(args)` the module or package names (made by the compiler
    /// before code is compiled: virtual calls see the classes that exist then; until they
    /// dispatch through tables, A3)
    SpecUse(SpecUse),
    /// a generate loop: `for (init_var = init; cond; step_var = step)`
    GenFor {
        /// the loop variable the initialization assigns
        init_var: String,
        /// the start value
        init: Expr,
        /// the condition
        cond: Expr,
        /// the loop variable the step assigns
        step_var: String,
        /// the step's value
        step: Expr,
        /// its name
        name: Option<String>,
        /// its items
        items: Vec<Item>,
        /// where it is in the source
        line: Loc,
    },
    /// a generate `if`
    GenIf {
        /// the condition
        cond: Expr,
        /// the items when the condition holds
        then_items: Vec<Item>,
        /// the name of that block
        then_name: Option<String>,
        /// the items otherwise
        else_items: Vec<Item>,
        /// the name of that block
        else_name: Option<String>,
        /// the whole block of an enclosing conditional (written without begin-end): its blocks
        /// are in the enclosing conditional's scope (IEEE 1800 27.5)
        direct: bool,
        /// where it is in the source
        line: Loc,
    },
    /// a generate `case`
    GenCase {
        /// the expression
        expr: Expr,
        /// the arms: (labels (empty: default), block name, items)
        arms: Vec<(Vec<Expr>, Option<String>, Vec<Item>)>,
        /// (as for `GenIf`)
        direct: bool,
        /// where it is in the source
        line: Loc,
    },
    /// a named or unnamed generate block
    GenBlock {
        /// its name
        name: Option<String>,
        /// its items
        items: Vec<Item>,
        /// where it is in the source
        line: Loc,
    },
    /// gate primitive: and/or/nand/nor/xor/xnor/not/buf
    /// `dims`: an array of gate instances, e.g. `buf b[7:0] (o, i);`
    Gate {
        /// the gate keyword
        kind: String,
        /// the instance name
        inst_name: Option<String>,
        /// its unpacked dimensions
        dims: Option<Range>,
        /// its terminals (the outputs first)
        terms: Vec<Expr>,
        /// its drive strength (strength0, strength1)
        strength: Option<(u8, u8)>,
        /// its delay
        delay: Option<Expr>,
        /// where it is in the source
        line: Loc,
    },
    /// a concurrent assertion
    Assert(Box<ConcAssert>),
    /// an elaboration system task (IEEE 1800-2017 20.11): `$fatal`, `$error`, `$warning`,
    /// `$info` as an item, reported when its scope is elaborated
    ElabTask {
        /// its name
        name: String,
        /// the arguments
        args: Vec<Option<Expr>>,
        /// where it is in the source
        line: Loc,
    },
    /// a typedef
    Typedef(std::rc::Rc<Typedef>),
    /// a clocking block with its clocking signals (IEEE 1800-2017 14)
    Clocking(std::rc::Rc<Clocking>),
    /// attribute instances `(* name = value *)` (IEEE 1800-2017 5.12): no meaning, but a
    /// value must be a constant expression of the scope
    Attributes {
        /// the attributes: names and values
        attrs: Vec<(String, Option<Expr>)>,
        /// where they are in the source
        line: Loc,
    },
}

/// A clocking block (IEEE 1800-2017 14.3) with its skews resolved: `name` is a scope holding
/// the sampled inputs (`name.x`), the event of the block (`@(name)`), and the target of
/// synchronous drives (`name.y <= v`).
#[derive(Debug, Clone)]
pub struct Clocking {
    /// its name (an unnamed default clocking block: empty)
    pub name: String,
    /// the default clocking of its scope (`##n` waits for its events)
    pub default: bool,
    /// the clocking event
    pub event: EventCtl,
    /// the clocking signals
    pub signals: Vec<ClockingSignal>,
    /// where it is in the source
    pub line: Loc,
}

/// A clocking signal of a clocking block.
#[derive(Debug, Clone)]
pub struct ClockingSignal {
    /// its name in the block
    pub name: String,
    /// its direction
    pub dir: Dir,
    /// the input skew (of an input or inout)
    pub input: ClockSkew,
    /// the output skew (of an output or inout)
    pub output: ClockSkew,
    /// the signal it samples or drives (the name itself, or the `= expr` given)
    pub signal: Expr,
    /// where it is in the source
    pub line: Loc,
}

/// The skew of a clocking signal (IEEE 1800-2017 14.4).
#[derive(Debug, Clone)]
pub enum ClockSkew {
    /// `1step`: the value before the time step of the clocking event
    Step,
    /// `#d` (in the time unit of the scope)
    Delay(Expr),
}

/// A concurrent assertion (IEEE 1800-2017 16.14): `assert property`, `assume property`,
/// `cover property` or `cover sequence`. Its expressions are evaluated on sampled values
/// (16.5.1) at the ticks of `clock`.
#[derive(Debug, Clone)]
pub struct ConcAssert {
    /// its kind
    pub kind: AssertKind,
    /// the assertion's label: a scope for its action blocks
    pub label: Option<String>,
    /// the clocking event: the property's own, else that of the default clocking
    pub clock: EventCtl,
    /// `disable iff (e)` (or `default disable iff`): evaluated on current values
    pub disable: Option<Expr>,
    /// the property
    pub prop: Property,
    /// the pass action
    pub pass: Stmt,
    /// the fail action; the default reports an error
    pub fail: Stmt,
    /// the property of an `expect` (IEEE 1800-2017 16.17): the 1-bit variable whose value 1
    /// at a tick starts the one attempt (the tick clears it); None: one starts at each tick
    pub start: Option<Expr>,
    /// an assertion in a procedure (IEEE 1800-2017 16.14.6, `Stmt::ProcAssert`): an attempt
    /// is queued where the procedure reaches it, with the values of the automatic variables
    /// it reads; its ticks are in the Reactive region, after the procedure has run
    pub procedural: bool,
    /// a hidden `cover sequence` giving the end points of a sequence (`.triggered`,
    /// `.matched`, 16.13.5-6): at each tick where an attempt matches, event `<n>` is
    /// triggered and the 32-bit counter `<n>c` incremented (before the Reactive region)
    pub endpoint: Option<String>,
    /// the hidden variables of the local variables of its sequences and properties (each
    /// thread of an attempt has its own values, IEEE 1800-2017 16.10), declared as module
    /// items
    pub locals: Vec<String>,
    /// where it is in the source
    pub line: Loc,
}

/// The kind of a concurrent assertion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssertKind {
    /// `assert property`
    Assert,
    /// `assume property`
    Assume,
    /// `cover property`: non-vacuous successes run the pass action
    Cover,
    /// `cover sequence`: every match runs the pass action
    CoverSeq,
}

/// A property (IEEE 1800-2017 16.12).
#[derive(Debug, Clone)]
pub enum Property {
    /// holds when the sequence matches (weak: an attempt still running at the end passes)
    Seq(Sequence),
    /// `not p`
    Not(Box<Property>),
    /// `p and q`
    And(Box<Property>, Box<Property>),
    /// `p or q`
    Or(Box<Property>, Box<Property>),
    /// `ante |-> cons`, `ante |=> cons` (`next`)
    Implies {
        /// the antecedent
        ante: Sequence,
        /// `|=>` (else `|->`)
        next: bool,
        /// the consequent
        cons: Box<Property>,
    },
    /// `if (e) p [else q]`
    If(Expr, Box<Property>, Option<Box<Property>>),
    /// `@(ev) p`: `p` on the ticks of another clock than the one around it (a multiclocked
    /// property, IEEE 1800-2017 16.13.2)
    Clocked(EventCtl, Box<Property>),
    /// `p` after its local variables (`ConcAssert::locals`) get their initial values,
    /// evaluated at its first tick (IEEE 1800-2017 16.10)
    Init(Vec<(String, Expr)>, Box<Property>),
    /// `strong(s)` (16.12.2): as `Seq`, but at the end of simulation an attempt that has not
    /// matched fails
    Strong(Sequence),
    /// `accept_on (c) p`, `reject_on (c) p` and their `sync_` forms (16.12.14): `p`, ended as
    /// a success (`accept`) or a failure where `c` holds (on sampled values); not `sync`:
    /// also where it held between the ticks
    Abort {
        /// `accept_on` (else `reject_on`)
        accept: bool,
        /// `sync_accept_on`, `sync_reject_on`: checked at the ticks only
        sync: bool,
        /// the abort condition
        cond: Expr,
        /// the property
        prop: Box<Property>,
    },
}

/// A number of clock ticks `[lo:hi]` (`##`, repetitions): `hi` None is `lo` alone; `$` is
/// `unbounded`. The bounds are constant expressions.
#[derive(Debug, Clone)]
pub struct Cycles {
    /// the lower bound
    pub lo: Expr,
    /// the upper bound (None: \`lo\` alone)
    pub hi: Option<Expr>,
    /// the upper bound is `$`
    pub unbounded: bool,
}

/// A sequence (IEEE 1800-2017 16.7-16.9) over the ticks of the assertion's clock.
#[derive(Debug, Clone)]
pub enum Sequence {
    /// a boolean expression for one tick (true: known nonzero)
    Bool(Expr),
    /// `a ##n b`; without `a` (`##n b`) the attempt's first tick is `1'b1`
    Delay(Option<Box<Sequence>>, Cycles, Box<Sequence>),
    /// `s[*n]`
    Repeat(Box<Sequence>, Cycles),
    /// `b[->n]`
    Goto(Expr, Cycles),
    /// `b[=n]`
    NonCons(Expr, Cycles),
    /// `s or t`
    Or(Box<Sequence>, Box<Sequence>),
    /// `s and t`
    And(Box<Sequence>, Box<Sequence>),
    /// `s intersect t`
    Intersect(Box<Sequence>, Box<Sequence>),
    /// `b throughout s`
    Throughout(Expr, Box<Sequence>),
    /// `s within t`
    Within(Box<Sequence>, Box<Sequence>),
    /// `@(ev) s`: `s` on the ticks of another clock than the one around it (a multiclocked
    /// sequence, IEEE 1800-2017 16.13.1)
    Clocked(EventCtl, Box<Sequence>),
    /// `(s, v = e, f(x))`: at each match of `s`, its match items in order (IEEE 1800-2017
    /// 16.10, 16.11)
    Match(Box<Sequence>, Vec<SeqItem>),
    /// `s` after its local variables (`ConcAssert::locals`) get their initial values,
    /// evaluated at its first tick (IEEE 1800-2017 16.10)
    Init(Vec<(String, Expr)>, Box<Sequence>),
    /// `first_match(s)` (16.9.8): the matches of `s` at the first tick where it matches
    FirstMatch(Box<Sequence>),
}

/// A match item of a sequence.
#[derive(Debug, Clone)]
pub enum SeqItem {
    /// local variable `.0` (`ConcAssert::locals`) gets the value (cast to its type)
    Assign(String, Expr),
    /// a subroutine call, run in the Reactive region of the match's time step with the
    /// arguments' values at the match
    Call(Box<Stmt>),
}

/// A class declaration. Inside its methods, the class's properties and methods (also
/// inherited ones) are reached through `this` (`ExprKind::Member(this, p)`,
/// `ExprKind::MethodCall(this, m, ..)`); `super` names `this` as the base class.
#[derive(Debug, Clone)]
pub struct ClassDecl {
    /// its name
    pub name: String,
    /// the parameter ports `#(...)` of a parameterized class (`Item::Param` and
    /// `Item::TypeParam`): each specialization has its own values
    pub params: Vec<Item>,
    /// the specializations the class names (`Item::SpecUse`, made in its scope)
    pub spec_uses: Vec<SpecUse>,
    /// `extends B` and the arguments of `extends B(args)` (for B's constructor)
    pub base: Option<String>,
    /// `extends B #(params)`: B's parameter values as written (the compiler specializes B
    /// in the class's scope)
    pub base_params: Option<std::rc::Rc<Vec<Conn>>>,
    /// the arguments of `extends B(args)`
    pub base_args: Option<Vec<Expr>>,
    /// an interface class (IEEE 1800-2017 8.26): pure virtual methods, types and parameters
    pub interface: bool,
    /// the interface classes the class implements (an interface class: extends)
    /// (with parameter values as written, `I #(..)`: specialized in the class's scope)
    pub interfaces: Vec<(String, Option<std::rc::Rc<Vec<Conn>>>)>,
    /// properties (each object has its own), with their initializers
    pub props: Vec<Decl>,
    /// the static properties (`Item::Decl`): declared in the class's scope (of each
    /// specialization), where its methods find them
    pub static_props: Vec<Item>,
    /// the classes declared in the class (`Item::Class`, IEEE 1800-2017 8.23): declared in
    /// its scope
    pub classes: Vec<Item>,
    /// the typedefs declared in the class itself
    pub typedefs: Vec<std::rc::Rc<Typedef>>,
    /// parameters, local parameters and enum types declared in the class (in its scope), in
    /// order
    pub consts: Vec<LocalConst>,
    /// methods; a constructor is named `new`. Methods are automatic.
    pub methods: Vec<SubroutineDecl>,
    /// the methods declared `virtual`
    pub virtuals: Vec<String>,
    /// the methods declared `pure virtual` (their bodies are empty)
    pub pures: Vec<String>,
    /// the methods declared `static` (no `this`)
    pub statics: Vec<String>,
    /// `virtual class`: no objects of its own
    pub abstract_: bool,
    /// properties and methods declared `local` (true) or `protected` (false)
    pub hidden: Vec<(String, bool)>,
    /// the `rand` properties (`randc`: true); a static one by its variable's name (`C$p`)
    pub rand: Vec<(String, bool)>,
    /// constraint blocks (IEEE 1800-2017 18.5); in their expressions the class's properties
    /// are reached through `this`
    pub constraints: Vec<Constraint>,
    /// the pure constraints the class declares (IEEE 1800-2017 18.5.2)
    pub pure_constraints: Vec<String>,
    /// the class of an embedded covergroup (IEEE 1800-2017 19.4): `new` passes the object of
    /// the enclosing class as its first argument
    pub embedded: bool,
    /// where it is in the source
    pub line: Loc,
}

/// `constraint name { items }`.
#[derive(Debug, Clone)]
pub struct Constraint {
    /// its name
    pub name: String,
    /// `static constraint`
    pub static_: bool,
    /// its items
    pub items: Vec<CItem>,
    /// where it is in the source
    pub line: Loc,
}

/// A constraint item (IEEE 1800-2017 18.5).
#[derive(Debug, Clone)]
pub enum CItem {
    /// an expression that must be true (`soft`: unless it conflicts with others)
    Expr {
        /// `soft`
        soft: bool,
        /// the expression
        e: Expr,
    },
    /// `e inside {set}`: values and ranges `[lo:hi]`
    Inside {
        /// `soft`
        soft: bool,
        /// the expression
        e: Expr,
        /// the values and ranges `[lo:hi]`
        set: Vec<(Expr, Option<Expr>)>,
    },
    /// `e dist {items}`
    Dist {
        /// `soft`
        soft: bool,
        /// the expression
        e: Expr,
        /// its items
        items: Vec<DistItem>,
    },
    /// `guard -> items`
    Implies(Expr, Vec<CItem>),
    /// `if (cond) items else items`
    If(Expr, Vec<CItem>, Vec<CItem>),
    /// `foreach (arr[i, j]) items`
    Foreach {
        /// the array
        arr: Expr,
        /// the loop variables per dimension (None: a skipped dimension)
        vars: Vec<Option<String>>,
        /// its items
        items: Vec<CItem>,
    },
    /// `unique {values}`
    Unique(Vec<Expr>),
    /// `solve a before b`: it changes only how likely the solutions are
    SolveBefore,
    /// `disable soft e`
    DisableSoft(Expr),
}

/// A `dist` item: a value or range `[lo:hi]` with its weight (`per_value`: `:=`, each value
/// of the range has it; else `:/`, the range shares it).
#[derive(Debug, Clone)]
pub struct DistItem {
    /// the value, or the lower bound of the range
    pub lo: Expr,
    /// the upper bound of the range
    pub hi: Option<Expr>,
    /// `:=` (else `:/`)
    pub per_value: bool,
    /// the weight
    pub weight: Expr,
}

/// An edge of an event control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    /// any change
    Any,
    /// `posedge`
    Pos,
    /// `negedge`
    Neg,
}

/// An event control.
#[derive(Debug, Clone)]
pub enum EventCtl {
    /// `@*`: the expressions the statement reads
    Star,
    /// `@(edge e or ...)`
    List(Vec<(Edge, Expr)>),
}


/// A case keyword.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseKind {
    /// `case`
    Case,
    /// `casez`
    CaseZ,
    /// `casex`
    CaseX,
}

/// A delay or event control of a statement or assignment.
#[derive(Debug, Clone)]
pub enum Timing {
    /// `#d`
    Delay(Expr),
    /// `@(...)`
    Event(EventCtl),
    /// intra-assignment `repeat (n) @(ev)`
    Repeat(Expr, EventCtl),
    /// `##n`: n events of the default clocking block (IEEE 1800-2017 14.11); of a
    /// synchronous drive, of the block driven (14.16)
    Cycle(Expr),
}

/// A statement.
#[derive(Debug, Clone)]
pub enum Stmt {
    /// `;`
    Null,
    /// a concurrent assertion in a procedure (IEEE 1800-2017 16.14.6): reaching it queues an
    /// attempt, with the values the automatic variables it reads have here
    ProcAssert(Box<ConcAssert>),
    /// the procedure resumes: the attempts of its procedural assertions queued in this time
    /// step are dropped (16.14.6.2)
    AssertFlush,
    /// `begin ... end` or `fork ... join`
    Block {
        /// its name
        name: Option<String>,
        /// its declarations
        decls: Vec<Decl>,
        /// the block's imports
        imports: Vec<Import>,
        /// parameters and enum types declared in the block
        params: Vec<LocalConst>,
        /// typedefs declared in the block
        typedefs: Vec<std::rc::Rc<Typedef>>,
        /// the statements
        stmts: Vec<Stmt>,
        /// the join kind of a `fork` (None: `begin`)
        fork: Option<Join>,
    },
    /// a blocking or nonblocking assignment
    Assign {
        /// the target
        lhs: Expr,
        /// the value
        rhs: Expr,
        /// `<=` (else `=`)
        nonblocking: bool,
        /// an intra-assignment delay or event control
        timing: Option<Timing>,
        /// where it is in the source
        line: Loc,
    },
    /// `if` / `else`
    If {
        /// the condition
        cond: Expr,
        /// the statement when the condition holds
        then_s: Box<Stmt>,
        /// the statement otherwise
        else_s: Option<Box<Stmt>>,
        /// where it is in the source
        line: Loc,
    },
    /// `if (a &&& e matches p ...) then else` (IEEE 1800-2017 12.6.2): the parts of the
    /// condition, left to right; the pattern variables are visible in `then_s`
    IfMatches {
        /// the condition
        cond: Vec<CondPart>,
        /// the statement when the condition holds
        then_s: Box<Stmt>,
        /// the statement otherwise
        else_s: Option<Box<Stmt>>,
        /// where it is in the source
        line: Loc,
    },
    /// `case (e) matches` (12.6.1): the first item whose pattern matches and whose guard
    /// holds runs, else `default`; `unique`: `priority` (no item matching is reported;
    /// `unique case ... matches` is not supported)
    CaseMatches {
        /// its kind
        kind: CaseKind,
        /// `unique` / `priority`
        unique: bool,
        /// the expression
        expr: Expr,
        /// its items
        items: Vec<MatchItem>,
        /// the `default` statement
        default: Option<Box<Stmt>>,
        /// where it is in the source
        line: Loc,
    },
    /// a case statement: arms of labels and a statement
    Case {
        /// its kind
        kind: CaseKind,
        /// the expression
        expr: Expr,
        /// the arms: (labels, statement)
        arms: Vec<(Vec<Expr>, Stmt)>,
        /// the `default` statement
        default: Option<Box<Stmt>>,
        /// where it is in the source
        line: Loc,
    },
    /// a `for` loop
    For {
        /// the initialization statement
        init: Box<Stmt>,
        /// the condition
        cond: Expr,
        /// the step statement
        step: Box<Stmt>,
        /// its body
        body: Box<Stmt>,
        /// where it is in the source
        line: Loc,
    },
    /// a `while` loop
    While {
        /// the condition
        cond: Expr,
        /// its body
        body: Box<Stmt>,
        /// where it is in the source
        line: Loc,
    },
    /// a `do ... while` loop
    DoWhile {
        /// the condition
        cond: Expr,
        /// its body
        body: Box<Stmt>,
        /// where it is in the source
        line: Loc,
    },
    /// a `repeat` loop
    Repeat {
        /// the number of iterations
        count: Expr,
        /// its body
        body: Box<Stmt>,
        /// where it is in the source
        line: Loc,
    },
    /// a `forever` loop
    Forever {
        /// its body
        body: Box<Stmt>,
        /// where it is in the source
        line: Loc,
    },
    /// a statement after a delay or event control
    Timed {
        /// the delay or event control
        timing: Timing,
        /// its body
        body: Box<Stmt>,
        /// where it is in the source
        line: Loc,
    },
    /// `wait (cond) stmt`
    Wait {
        /// the condition
        cond: Expr,
        /// its body
        body: Box<Stmt>,
        /// where it is in the source
        line: Loc,
    },
    /// the body of an imported DPI-C subroutine (IEEE 1800-2017 35.5): the call of its C
    /// function with the subroutine's arguments
    Foreign(std::rc::Rc<ForeignImport>),
    /// the body of an `extern` task or function of an interface (IEEE 1800-2017 25.7.4): a
    /// call runs the one a module connected to the interface defines (`task port.name`);
    /// `forkjoin`: those of all such modules, at once
    Exported {
        /// `extern forkjoin`
        forkjoin: bool,
    },
    /// a system task call
    SysTask {
        /// its name
        name: String,
        /// the arguments
        args: Vec<Option<Expr>>,
        /// where it is in the source
        line: Loc,
    },
    /// a call of a module task (or a void function)
    TaskCall {
        /// its name
        name: String,
        /// the arguments
        args: Vec<Expr>,
        /// where it is in the source
        line: Loc,
    },
    /// a method call as a statement (a task, or a function whose result is not used)
    MethodCall {
        /// the object
        obj: Expr,
        /// its name
        name: String,
        /// the arguments
        args: Vec<Expr>,
        /// where it is in the source
        line: Loc,
    },
    /// `C::m(args);`: a static method call as a statement
    StaticCall {
        /// the class
        class: ClassRef,
        /// its name
        name: String,
        /// the arguments
        args: Vec<Expr>,
        /// where it is in the source
        line: Loc,
    },
    /// `disable name`
    Disable {
        /// its name
        name: String,
        /// where it is in the source
        line: Loc,
    },
    /// `force lhs = rhs` (`rhs` None: `release lhs`)
    Force {
        /// the target
        lhs: Expr,
        /// the value
        rhs: Option<Expr>,
        /// where it is in the source
        line: Loc,
    },
    /// `-> e` / `->> e` (nonblocking: in the NBA region): a module's event (a name) or an
    /// event property
    Trigger {
        /// the event
        target: Expr,
        /// `->>` (else `->`)
        nonblocking: bool,
        /// where it is in the source
        line: Loc,
    },
    /// `return [value]`
    Return {
        /// the value returned
        value: Option<Expr>,
        /// where it is in the source
        line: Loc,
    },
    /// `break`
    Break {
        /// where it is in the source
        line: Loc,
    },
    /// `continue`
    Continue {
        /// where it is in the source
        line: Loc,
    },
    /// `void'(f(...))`: a function call whose value is not used; also an array method with
    /// `with` called as a statement (`q.sort with (e);`)
    Discard {
        /// the expression
        e: Expr,
        /// where it is in the source
        line: Loc,
    },
    /// `wait fork`: until the fork branches the process started have ended
    WaitFork {
        /// where it is in the source
        line: Loc,
    },
    /// `foreach (array[i, j])` over an array the compiler resolves (a member, an element, a
    /// name declared elsewhere): one loop per named variable (None: a skipped dimension)
    Foreach {
        /// the array
        array: Expr,
        /// the loop variables per dimension (None: a skipped dimension)
        vars: Vec<Option<String>>,
        /// its body
        body: Box<Stmt>,
        /// where it is in the source
        line: Loc,
    },
    /// no branch of a `unique` / `priority` if or case statement was taken (IEEE 1800-2017
    /// 12.4.2, 12.5.3): a warning at run time
    NoMatch {
        /// a case statement (else an if statement)
        case: bool,
        /// where it is in the source
        line: Loc,
    },
    /// a deferred immediate assertion (IEEE 1800-2017 16.4): the condition is evaluated
    /// here, the action runs in the Reactive region (`#0`) or the Postponed region (`final`)
    /// of the time step, once for the last evaluation in it
    Deferred {
        /// `final` (else `#0`)
        final_: bool,
        /// a `cover` (else `assert` / `assume`)
        cover: bool,
        /// the condition
        cond: Expr,
        /// the pass action
        pass: Box<Stmt>,
        /// the fail action
        fail: Box<Stmt>,
        /// where it is in the source
        line: Loc,
    },
}


/// A binary operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    /// `~^`
    Xnor,
    /// `&&`
    LAnd,
    /// `||`
    LOr,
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
    /// an `inside` set's value test (IEEE 1800-2017 11.4.13): `==?` of integral operands,
    /// `==` of others (strings, reals)
    InsideEq,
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

/// An expression with where it starts (`Loc::NONE`: synthesized, no location of its own).
#[derive(Clone)]
pub struct Expr {
    /// its kind
    pub kind: ExprKind,
    /// where it is in the source
    pub line: Loc,
}

/// Only the expression itself: `{:?}` serves as a key of an expression in places, where
/// two equal expressions on different lines are the same.
impl std::fmt::Debug for Expr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.kind.fmt(f)
    }
}

impl Expr {
    /// An expression of `kind` at `line`.
    pub fn new(kind: ExprKind, line: Loc) -> Expr {
        Expr { kind, line }
    }
}

impl Expr {
    /// Calls `f` for each direct subexpression (also those of patterns and of the constraints
    /// of `randomize() with`).
    pub fn for_each_child_mut(&mut self, f: &mut dyn FnMut(&mut Expr)) {
        use ExprKind as K;
        match &mut self.kind {
            K::Num(_) | K::Real(_) | K::Str(_) | K::Ident(_) | K::Matched(_) | K::Hier(_) | K::Type(_) | K::Null | K::EmptyArg | K::Last | K::ClassMember { .. } => {}
            K::Index(a, b) | K::Binary(_, a, b) => {
                f(a);
                f(b);
            }
            K::Range(a, b, c) | K::IndexedRange(a, b, c, _) | K::Cond(a, b, c) => {
                f(a);
                f(b);
                f(c);
            }
            K::Unary(_, a) | K::Cast(_, a) | K::Member(a, _) | K::NamedArg(_, a) | K::NewCopy(a) | K::IncDec { e: a, .. } | K::TagIs(a, _) | K::Unchecked(a) => f(a),
            K::Tagged(_, a) => {
                if let Some(a) = a {
                    f(a);
                }
            }
            K::AssignExpr { lhs, rhs } => {
                f(lhs);
                f(rhs);
            }
            K::Concat(v) | K::Call(_, v) | K::SysCall(_, v) | K::New(v) | K::NewTyped(_, v) | K::StaticCall(_, _, v) | K::DelayList { delays: v, .. } => v.iter_mut().for_each(f),
            K::SizeCast { width, e, .. } => {
                f(width);
                f(e);
            }
            K::Stream { slice, items, .. } => {
                if let Some(s) = slice {
                    f(s);
                }
                items.iter_mut().for_each(f);
            }
            K::Repl(a, v) | K::MethodCall(a, _, v) => {
                f(a);
                v.iter_mut().for_each(f);
            }
            K::Pattern(_, items) => {
                for it in items {
                    match it {
                        PatItem::Pos(e) | PatItem::Key(_, e) | PatItem::Default(e) | PatItem::Type(_, e) => f(e),
                        PatItem::Index(a, b) => {
                            f(a);
                            f(b);
                        }
                        PatItem::Repl(n, v) => {
                            f(n);
                            v.iter_mut().for_each(&mut *f);
                        }
                    }
                }
            }
            K::NewArray(a, b) => {
                f(a);
                if let Some(b) = b {
                    f(b);
                }
            }
            K::CondMatches(parts, a, b) => {
                parts.iter_mut().for_each(|p| p.for_each_expr_mut(&mut *f));
                f(a);
                f(b);
            }
            K::ArrayWith { arr, with, .. } => {
                f(arr);
                f(with);
            }
            K::Randomize { obj, vars, with, .. } => {
                if let Some(o) = obj {
                    f(o);
                }
                vars.iter_mut().for_each(&mut *f);
                for it in with.iter_mut().flatten() {
                    it.for_each_expr_mut(f);
                }
            }
        }
    }

    /// Whether `f` holds for this expression or one inside it.
    pub fn any(&self, f: &dyn Fn(&Expr) -> bool) -> bool {
        if f(self) {
            return true;
        }
        let mut found = false;
        self.for_each_child(&mut |c| found = found || c.any(f));
        found
    }

    /// Calls `f` for each direct subexpression (`for_each_child_mut`).
    pub fn for_each_child(&self, f: &mut dyn FnMut(&Expr)) {
        use ExprKind as K;
        match &self.kind {
            K::Num(_) | K::Real(_) | K::Str(_) | K::Ident(_) | K::Matched(_) | K::Hier(_) | K::Type(_) | K::Null | K::EmptyArg | K::Last | K::ClassMember { .. } => {}
            K::Index(a, b) | K::Binary(_, a, b) | K::AssignExpr { lhs: a, rhs: b } => {
                f(a);
                f(b);
            }
            K::Range(a, b, c) | K::IndexedRange(a, b, c, _) | K::Cond(a, b, c) => {
                f(a);
                f(b);
                f(c);
            }
            K::Unary(_, a) | K::Cast(_, a) | K::Member(a, _) | K::NamedArg(_, a) | K::NewCopy(a) | K::IncDec { e: a, .. } | K::TagIs(a, _) | K::Unchecked(a) => f(a),
            K::Tagged(_, a) => {
                if let Some(a) = a {
                    f(a);
                }
            }
            K::Concat(v) | K::Call(_, v) | K::SysCall(_, v) | K::New(v) | K::NewTyped(_, v) | K::StaticCall(_, _, v) | K::DelayList { delays: v, .. } => v.iter().for_each(f),
            K::SizeCast { width, e, .. } => {
                f(width);
                f(e);
            }
            K::Stream { slice, items, .. } => {
                if let Some(s) = slice {
                    f(s);
                }
                items.iter().for_each(f);
            }
            K::Repl(a, v) | K::MethodCall(a, _, v) => {
                f(a);
                v.iter().for_each(f);
            }
            K::Pattern(_, items) => {
                for it in items {
                    match it {
                        PatItem::Pos(e) | PatItem::Key(_, e) | PatItem::Default(e) | PatItem::Type(_, e) => f(e),
                        PatItem::Index(a, b) => {
                            f(a);
                            f(b);
                        }
                        PatItem::Repl(n, v) => {
                            f(n);
                            v.iter().for_each(&mut *f);
                        }
                    }
                }
            }
            K::NewArray(a, b) => {
                f(a);
                if let Some(b) = b {
                    f(b);
                }
            }
            K::CondMatches(parts, a, b) => {
                let mut v = Vec::new();
                parts.iter().for_each(|p| p.exprs(&mut v));
                v.into_iter().for_each(&mut *f);
                f(a);
                f(b);
            }
            K::ArrayWith { arr, with, .. } => {
                f(arr);
                f(with);
            }
            K::Randomize { obj, vars, with, .. } => {
                if let Some(o) = obj {
                    f(o);
                }
                vars.iter().for_each(&mut *f);
                for it in with.iter().flatten() {
                    it.for_each_expr(f);
                }
            }
        }
    }

    /// Gives this expression and the subexpressions without a location of their own `line`.
    pub fn fill_line(&mut self, line: Loc) {
        if !self.line.is_none() || line.is_none() {
            return;
        }
        self.line = line;
        self.for_each_child_mut(&mut |c| c.fill_line(line));
    }
}

impl CItem {
    /// Calls `f` for each expression of the item (and of the items inside it).
    pub fn for_each_expr(&self, f: &mut dyn FnMut(&Expr)) {
        match self {
            CItem::Expr { e, .. } | CItem::DisableSoft(e) => f(e),
            CItem::Inside { e, set, .. } => {
                f(e);
                for (a, b) in set {
                    f(a);
                    if let Some(b) = b {
                        f(b);
                    }
                }
            }
            CItem::Dist { e, items, .. } => {
                f(e);
                for d in items {
                    f(&d.lo);
                    if let Some(h) = &d.hi {
                        f(h);
                    }
                    f(&d.weight);
                }
            }
            CItem::Implies(g, items) => {
                f(g);
                items.iter().for_each(|i| i.for_each_expr(f));
            }
            CItem::If(c, a, b) => {
                f(c);
                a.iter().chain(b.iter()).for_each(|i| i.for_each_expr(f));
            }
            CItem::Foreach { arr, items, .. } => {
                f(arr);
                items.iter().for_each(|i| i.for_each_expr(f));
            }
            CItem::Unique(v) => v.iter().for_each(f),
            CItem::SolveBefore => {}
        }
    }

    /// Calls `f` for each expression of the item (and of the items inside it).
    pub fn for_each_expr_mut(&mut self, f: &mut dyn FnMut(&mut Expr)) {
        match self {
            CItem::Expr { e, .. } | CItem::DisableSoft(e) => f(e),
            CItem::Inside { e, set, .. } => {
                f(e);
                for (a, b) in set {
                    f(a);
                    if let Some(b) = b {
                        f(b);
                    }
                }
            }
            CItem::Dist { e, items, .. } => {
                f(e);
                for d in items {
                    f(&mut d.lo);
                    if let Some(h) = &mut d.hi {
                        f(h);
                    }
                    f(&mut d.weight);
                }
            }
            CItem::Implies(g, items) => {
                f(g);
                items.iter_mut().for_each(|i| i.for_each_expr_mut(f));
            }
            CItem::If(c, a, b) => {
                f(c);
                a.iter_mut().chain(b.iter_mut()).for_each(|i| i.for_each_expr_mut(f));
            }
            CItem::Foreach { arr, items, .. } => {
                f(arr);
                items.iter_mut().for_each(|i| i.for_each_expr_mut(f));
            }
            CItem::Unique(v) => v.iter_mut().for_each(f),
            CItem::SolveBefore => {}
        }
    }
}

impl From<ExprKind> for Expr {
    /// an expression without a location (made by the compiler)
    fn from(kind: ExprKind) -> Expr {
        Expr { kind, line: Loc::NONE }
    }
}

/// The kind of an expression.
#[derive(Debug, Clone)]
pub enum ExprKind {
    /// a number literal
    Num(Number),
    /// a real literal
    Real(f64),
    /// a string literal
    Str(String),
    /// a simple name (resolved by the compiler)
    Ident(String),
    /// `s.matched` (IEEE 1800-2017 16.13.5), in a sequence: sequence `s` reached its end
    /// point since the last tick of the clock of the sequence reading it; the name of the
    /// counter of its end points (`ConcAssert::endpoint`)
    Matched(String),
    /// hierarchical a.b.c
    Hier(Vec<String>),
    /// `a[i]`
    Index(Box<Expr>, Box<Expr>),
    /// [msb:lsb]
    Range(Box<Expr>, Box<Expr>, Box<Expr>),
    /// [base +: width] (up=true) or [base -: width]
    IndexedRange(Box<Expr>, Box<Expr>, Box<Expr>, bool),
    /// a unary operation
    Unary(UnOp, Box<Expr>),
    /// a binary operation
    Binary(BinOp, Box<Expr>, Box<Expr>),
    /// `c ? a : b`
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    /// `{a, b}`
    Concat(Vec<Expr>),
    /// `{n{a, b}}`
    Repl(Box<Expr>, Vec<Expr>),
    /// a call of a function: `f(args)`
    Call(String, Vec<Expr>),
    /// a system function call
    SysCall(String, Vec<Expr>),
    /// `N'(e)` (IEEE 1800-2017 6.24.1): `e` as a value of `width` bits (a constant
    /// expression), signed as `sign` says; also what the compiler makes of `T'(e)` for an
    /// integral type T
    SizeCast {
        /// the width
        width: Box<Expr>,
        /// the sign of the result
        sign: CastSign,
        /// the operand
        e: Box<Expr>,
    },
    /// a delay list `#(rise, fall[, turn-off])` (each a delay expression)
    DelayList {
        /// the delays
        delays: Vec<Expr>,
        /// the delay of a multi-bit module path output: the transition of its LSB picks
        /// the delay of all bits
        lsb_picks: bool,
    },
    /// a data type where a value can be a type (a type parameter's value)
    Type(std::rc::Rc<DataType>),
    /// `T'(e)` (IEEE 1800-2017 6.24.1): `e` converted to type T
    Cast(std::rc::Rc<DataType>, Box<Expr>),
    /// a member of a struct value: `v.f`
    Member(Box<Expr>, String),
    /// an assignment pattern `'{...}` / `T'{...}`: resolved against its type, or without one
    /// against the type of the target it is assigned to
    Pattern(Option<std::rc::Rc<DataType>>, Vec<PatItem>),
    /// `new[size]`, `new[size](init)`: a dynamic array
    NewArray(Box<Expr>, Option<Box<Expr>>),
    /// `null`
    Null,
    /// an empty argument of a call (`f(a, , c)`): the argument's default value
    EmptyArg,
    /// `.name(e)` in a call: the argument for port `name` (`EmptyArg` for `.name()`)
    NamedArg(String, Box<Expr>),
    /// `new` / `new(args)`: an object of the class the target's type names
    New(Vec<Expr>),
    /// `C::new(args)`: an object of class C
    NewTyped(ClassRef, Vec<Expr>),
    /// `new obj`: a shallow copy of an object
    NewCopy(Box<Expr>),
    /// `obj.m(args)` (`this.m`, `super.m`): a method call
    MethodCall(Box<Expr>, String, Vec<Expr>),
    /// `C::m(args)`: a call of static method m of class C (also `m(args)` in C's methods)
    StaticCall(ClassRef, String, Vec<Expr>),
    /// `arr.m with (e)` (IEEE 1800-2017 7.12): array method `m` with `e` evaluated for each
    /// element; in `e` the element is `$it<depth>` and its index `$ix<depth>` (`depth`:
    /// of `with` expressions nested in one another, from 0)
    ArrayWith {
        /// the array
        arr: Box<Expr>,
        /// the method
        method: String,
        /// the nesting depth (see above)
        depth: usize,
        /// the `with` expression
        with: Box<Expr>,
    },
    /// `obj.randomize(vars) with {constraints}` (IEEE 1800-2017 18.6, 18.7): obj None: of
    /// `this` (in a class), or `std::randomize(vars)` of variables (`std`, or no class
    /// around the call); `vars`: the
    /// properties (variables) to randomize, all `rand` ones if empty; a 32-bit value, 1 on
    /// success
    /// Names in `vars` and `with` are as written (the compiler binds those the object has to
    /// it, IEEE 1800-2017 18.7; `local::x` is the caller's `x`)
    Randomize {
        /// the object
        obj: Option<Box<Expr>>,
        /// the variables to randomize (empty: all `rand` ones)
        vars: Vec<Expr>,
        /// the inline constraints
        with: Option<Vec<CItem>>,
        /// `std::randomize`
        std: bool,
        /// `with (a, b)`: only these names are the object's (18.7.1)
        only: Option<Vec<String>>,
    },
    /// `$` in an index of a queue: its last index
    Last,
    /// `++x` / `x--` in an expression: assigns `x` and gives the new (prefix) or old value
    IncDec {
        /// written before the operand
        prefix: bool,
        /// `++` (else `--`)
        inc: bool,
        /// the expression
        e: Box<Expr>,
    },
    /// `(lhs = rhs)` in an expression (IEEE 1800-2017 11.3.6; `(a += b)` has `a + b` as
    /// `rhs`): assigns lhs (blocking) and gives its new value
    AssignExpr {
        /// the target
        lhs: Box<Expr>,
        /// the value
        rhs: Box<Expr>,
    },
    /// `T::x` through a type parameter `T` (a class, known per specialization), `C #(..)::x`
    /// of a specialization: a static property or a constant of the class (`T::f()` is a
    /// `StaticCall` of `T`)
    ClassMember {
        /// the class
        class: ClassRef,
        /// its name
        name: String,
    },
    /// a streaming concatenation (IEEE 1800-2017 11.4.14): `{>> {items}}` (the items as a
    /// stream), `{<< slice {items}}` (blocks of `slice` bits, a constant or a type, from the
    /// right end in reverse order; default 1)
    Stream {
        /// `<<` (else `>>`)
        left: bool,
        /// the slice size (see above)
        slice: Option<Box<Expr>>,
        /// its items
        items: Vec<Expr>,
    },
    /// `tagged M e` / `tagged M` (IEEE 1800-2017 11.9): a value of the tagged union type of
    /// the target it is assigned to, with tag M and member value `e` (None: a void member)
    Tagged(String, Option<Box<Expr>>),
    /// the tag of a tagged union value is member M (1 or 0, 0 for an unknown tag): the test of
    /// a `tagged M` pattern (IEEE 1800-2017 12.6)
    TagIs(Box<Expr>, String),
    /// a member chain read without the tag checks of the tagged unions in it: in the tests
    /// and variables of a pattern, after the tests of those tags
    Unchecked(Box<Expr>),
    /// `a &&& e matches p ... ? x : y` (IEEE 1800-2017 12.6.3): the pattern variables are
    /// visible in `x`
    CondMatches(Vec<CondPart>, Box<Expr>, Box<Expr>),
}

/// The sign of the result of a size cast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CastSign {
    /// unsigned
    Unsigned,
    /// signed
    Signed,
    /// that of the operand
    Operand,
}

/// A pattern (IEEE 1800-2017 12.6).
#[derive(Debug, Clone)]
pub enum MatchPattern {
    /// `.name`: a pattern variable
    Var(String),
    /// `.*`
    Wild,
    /// a constant the value equals
    Expr(Expr),
    /// `tagged M` / `tagged M p`
    Tagged(String, Option<Box<MatchPattern>>),
    /// `'{p, q}` / `'{name: p}`
    List(Vec<(Option<String>, MatchPattern)>),
}

impl MatchPattern {
    /// The names of its pattern variables.
    pub fn vars(&self, out: &mut Vec<String>) {
        match self {
            MatchPattern::Var(n) => out.push(n.clone()),
            MatchPattern::Tagged(_, Some(p)) => p.vars(out),
            MatchPattern::List(v) => v.iter().for_each(|x| x.1.vars(out)),
            _ => {}
        }
    }

    /// Calls `f` for each expression in it.
    pub fn for_each_expr_mut(&mut self, f: &mut dyn FnMut(&mut Expr)) {
        match self {
            MatchPattern::Expr(e) => f(e),
            MatchPattern::Tagged(_, Some(p)) => p.for_each_expr_mut(f),
            MatchPattern::List(v) => v.iter_mut().for_each(|x| x.1.for_each_expr_mut(f)),
            _ => {}
        }
    }
}

impl MatchPattern {
    /// Its expressions (the constants it compares with).
    pub fn exprs<'e>(&'e self, out: &mut Vec<&'e Expr>) {
        match self {
            MatchPattern::Expr(e) => out.push(e),
            MatchPattern::Tagged(_, Some(p)) => p.exprs(out),
            MatchPattern::List(v) => v.iter().for_each(|x| x.1.exprs(out)),
            _ => {}
        }
    }
}

impl CondPart {
    /// Its expressions.
    pub fn exprs<'e>(&'e self, out: &mut Vec<&'e Expr>) {
        match self {
            CondPart::Expr(e) => out.push(e),
            CondPart::Matches(e, p) => {
                out.push(e);
                p.exprs(out);
            }
        }
    }
}

impl Stmt {
    /// The statements of a pattern-matching statement (`IfMatches`, `CaseMatches`).
    pub fn match_bodies(&self) -> Vec<&Stmt> {
        match self {
            Stmt::IfMatches { then_s, else_s, .. } => std::iter::once(&**then_s).chain(else_s.as_deref()).collect(),
            Stmt::CaseMatches { items, default, .. } => items.iter().map(|i| &i.body).chain(default.as_deref()).collect(),
            _ => vec![],
        }
    }

    /// The expressions of a pattern-matching statement itself (not of its statements): the
    /// conditions and values matched, the constants of the patterns, the guards.
    pub fn match_exprs(&self) -> Vec<&Expr> {
        let mut out = Vec::new();
        match self {
            Stmt::IfMatches { cond, .. } => cond.iter().for_each(|c| c.exprs(&mut out)),
            Stmt::CaseMatches { expr, items, .. } => {
                out.push(expr);
                for i in items {
                    i.pattern.exprs(&mut out);
                    out.extend(i.guard.iter());
                }
            }
            _ => {}
        }
        out
    }
}

/// A part of a condition with patterns (`a &&& e matches p`).
#[derive(Debug, Clone)]
pub enum CondPart {
    /// a boolean condition
    Expr(Expr),
    /// `e matches pattern`
    Matches(Expr, MatchPattern),
}

impl CondPart {
    /// Calls `f` for each expression in it.
    pub fn for_each_expr_mut(&mut self, f: &mut dyn FnMut(&mut Expr)) {
        match self {
            CondPart::Expr(e) => f(e),
            CondPart::Matches(e, p) => {
                f(e);
                p.for_each_expr_mut(f);
            }
        }
    }
}

/// An item of `case ... matches`: its pattern, guard (`&&& g`) and statement.
#[derive(Debug, Clone)]
pub struct MatchItem {
    /// the pattern
    pub pattern: MatchPattern,
    /// the `&&& guard`
    pub guard: Option<Expr>,
    /// its body
    pub body: Stmt,
    /// where it is in the source
    pub line: Loc,
}

/// An item of an assignment pattern.
#[derive(Debug, Clone)]
pub enum PatItem {
    /// a value by position
    Pos(Expr),
    /// `member: value` (or, for an array, an index named by a parameter)
    Key(String, Expr),
    /// `index: value` (an array element)
    Index(Expr, Expr),
    /// `default: value`
    Default(Expr),
    /// `type: value`: the members of that type (IEEE 1800-2017 10.9.2)
    Type(std::rc::Rc<DataType>, Expr),
    /// `n{a, b}`: the items repeated n times, a constant (10.10.1)
    Repl(Expr, Vec<Expr>),
}

/// An unsized decimal number.
pub fn dec(v: u64) -> Number {
    Number { size: None, signed: true, base: 10, based: false, digits: v.to_string(), fill: false }
}
