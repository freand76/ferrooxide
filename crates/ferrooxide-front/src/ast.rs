pub use crate::lexer::Number;

pub use crate::syntax::tree::Loc;

/// The time unit and precision of a module without `timescale or timeunit (powers of ten of
/// seconds): 1ns / 1ns (IEEE 1800-2017 3.14.2.3 leaves it to the tool)
pub const DEFAULT_TIMESCALE: (i32, i32) = (-9, -9);

#[derive(Debug, Clone)]
pub struct Module {
    pub name: String,
    /// `timescale in effect for this module: (unit, precision) as powers of ten of seconds
    pub timescale: Option<(i32, i32)>,
    /// `default_nettype in effect ("wire", "wand", ..., "none"); None: wire
    pub default_nettype: Option<String>,
    /// `unconnected_drive pull1 (true) / pull0 (false): unconnected input ports are pulled
    pub unconnected_drive: Option<bool>,
    pub file: String,
    pub line: Loc,
    /// Port names in header order.
    pub ports: Vec<String>,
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
    /// packages (and `$unit`) whose variables the module sees after its own names
    pub imports: Vec<String>,
    /// a `program ... endprogram`
    pub program: bool,
    /// modules and programs declared inside this one (visible only here; those without
    /// ports are instantiated once, under their own name)
    pub nested: Vec<Module>,
    /// declared inside another module: names not found in it are looked up in the enclosing
    /// instance
    pub is_nested: bool,
}

/// A UDP table. Each row: input symbols ("0", "1", "x", "?", "b", "r", "f", "p", "n", "*" or an
/// edge like "(01)"), the current-state symbol for sequential UDPs, and the output ("0", "1",
/// "x", "-").
#[derive(Debug, Clone)]
pub struct UdpDef {
    pub sequential: bool,
    pub rows: Vec<(Vec<String>, Option<String>, String)>,
    /// `initial q = <value>;`
    pub init: Option<Expr>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Input,
    Output,
    Inout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NetType {
    #[default]
    Wire,
    Tri0,
    Tri1,
    Supply0,
    Supply1,
    Wand,
    Wor,
    Trireg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetKind {
    Wire,
    Reg,
    Integer,
    Time,
    Genvar,
    /// SV `int`, `byte`, `shortint`, `longint`, `bit` (treated as 4-state for now)
    Int(u32),
    /// `real` / `realtime`
    Real,
    /// named `event`
    Event,
    /// SystemVerilog `string` (a handle of an interned string)
    String,
    Bit,
    /// a class handle (64 bits; `Decl::ty` names the class)
    Class,
}

pub type Range = (Expr, Expr);

#[derive(Debug, Clone)]
pub struct Declarator {
    pub name: String,
    pub dims: Vec<Range>,
    /// a queue or dynamic array (then `dims` is empty)
    pub heap: Option<HeapKind>,
    /// each element of the queue, dynamic or associative array `heap` is itself one of the
    /// first kind, whose elements are of the next, ... (`int a[string][$]`, `typedef int
    /// q_t[$]; q_t a[string];`)
    pub inner: Vec<HeapKind>,
    pub init: Option<Expr>,
    pub line: Loc,
}

/// A data type as written (IEEE 1800-2017 6.2), its expressions lowered and its names
/// not resolved: the compiler resolves it (`Compiler::resolve_dt`).
#[derive(Debug, Clone)]
pub struct DataType {
    pub kind: TypeKind,
    /// `signed` / `unsigned` (None: not given)
    pub signed: Option<bool>,
    /// packed dimensions after the type, outermost first
    pub packed: Vec<Range>,
    pub line: Loc,
}

pub use crate::syntax::tree::{IntKw, RealKw};

impl DataType {
    /// A built-in integer type (`logic`, `int`, ...) with these packed dimensions.
    pub fn int(k: IntKw, signed: Option<bool>, packed: Vec<Range>, line: Loc) -> DataType {
        DataType { kind: TypeKind::Int(k), signed, packed, line }
    }

    /// `kind` alone.
    pub fn of(kind: TypeKind, line: Loc) -> DataType {
        DataType { kind, signed: None, packed: vec![], line }
    }

    /// The type as written of `t`: its own, that of a plain type (`of_kind`), else `t`
    /// itself (`TypeKind::Resolved`).
    pub fn of_sv(t: &std::rc::Rc<crate::lower::SvType>, line: Loc) -> DataType {
        match &*t.dt {
            Some(d) => (**d).clone(),
            None => DataType::of_kind(t, line).unwrap_or_else(|| DataType::of(TypeKind::Resolved(t.clone()), line)),
        }
    }

    /// The type as written of a plain type the lowering made (`SvType::flat`: a kind, sign
    /// and packed dimensions); None for others.
    pub fn of_kind(t: &crate::lower::SvType, line: Loc) -> Option<DataType> {
        if t.fields.is_some() || t.param.is_some() || t.class.is_some() || t.enum_names.is_some() || !t.unpacked.is_empty() || t.heap.is_some() {
            return None;
        }
        let k = |k| TypeKind::Int(k);
        let (kind, packed) = match t.kind {
            NetKind::Wire => (TypeKind::Implicit, t.dims.clone()),
            NetKind::Reg => (k(IntKw::Logic), t.dims.clone()),
            NetKind::Bit => (k(IntKw::Bit), t.dims.clone()),
            NetKind::Real => (TypeKind::Real(RealKw::Real), vec![]),
            NetKind::String => (TypeKind::String, vec![]),
            NetKind::Event => (TypeKind::Event, vec![]),
            // (an integer kind with a range of its own: a vector)
            NetKind::Int(_) if !t.int_kind => (k(IntKw::Bit), t.dims.clone()),
            NetKind::Integer | NetKind::Time if !t.int_kind => (k(IntKw::Logic), t.dims.clone()),
            NetKind::Integer => (k(IntKw::Integer), vec![]),
            NetKind::Time => (k(IntKw::Time), vec![]),
            NetKind::Int(8) => (k(IntKw::Byte), vec![]),
            NetKind::Int(16) => (k(IntKw::Shortint), vec![]),
            NetKind::Int(32) => (k(IntKw::Int), vec![]),
            NetKind::Int(64) => (k(IntKw::Longint), vec![]),
            _ => return None,
        };
        // (signing where it is not the type's own)
        let own = match &kind {
            TypeKind::Int(k) => matches!(k, IntKw::Integer | IntKw::Int | IntKw::Byte | IntKw::Shortint | IntKw::Longint),
            TypeKind::Implicit => false,
            _ => t.signed,
        };
        let signed = (t.signed != own).then_some(t.signed);
        Some(DataType { kind, signed, packed, line })
    }
}

#[derive(Debug, Clone)]
pub enum TypeKind {
    /// no type keyword (only signing and/or packed dimensions, or nothing)
    Implicit,
    Int(IntKw),
    Real(RealKw),
    String,
    Chandle,
    Event,
    Void,
    Struct(std::rc::Rc<StructType>),
    Enum(std::rc::Rc<EnumType>),
    /// a type name: a typedef, type parameter or class (`scope`: `p::T`, `C::T`)
    Named { scope: Option<String>, name: String },
    /// `C #(args)::T`: typedef T of a specialization
    SpecMember { class: ClassRef, name: String },
    /// `C #(args)`, `p::C #(args)`: the specialization of parameterized class C with these
    /// parameter values (a type in `args` as written), made where the type is resolved
    Spec { scope: Option<String>, name: String, args: std::rc::Rc<Vec<Conn>> },
    /// `virtual interface X` (a modport only restricts access)
    VirtualInterface(String),
    /// `type(e)` of an expression (`type(data_type)` is that type)
    TypeOf(Box<Expr>),
    /// a type the lowering resolved, without a form as written: the type of a variable or
    /// expression (`$typename(x)`), a specialization's argument (with its form as written
    /// inside, `SvType::dt`, tried first); until R4 slices 6 and 8
    Resolved(std::rc::Rc<crate::lower::SvType>),
}

#[derive(Debug, Clone)]
pub struct StructType {
    pub union: bool,
    pub tagged: bool,
    pub packed: bool,
    pub members: Vec<StructMember>,
}

/// One member of a struct or union (each declarator of a member declaration is one).
#[derive(Debug, Clone)]
pub struct StructMember {
    pub name: String,
    pub ty: DataType,
    /// unpacked dimensions (a member array of an unpacked struct)
    pub dims: Vec<Range>,
    /// the default value of a member of an unpacked struct (IEEE 1800-2017 7.2.2)
    pub default: Option<Expr>,
    pub line: Loc,
}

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
    pub name: String,
    pub value: Option<Expr>,
    pub line: Loc,
}

/// A constant declared in a class, subroutine or block, in declaration order: a parameter,
/// or the constants of an enum type a declaration there writes.
#[derive(Debug, Clone)]
pub enum LocalConst {
    Param(ParamDecl),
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

/// A type as written carried along with the lowering's resolved one (`SvType::dt`,
/// `Decl::dt`; None: made by the lowering). Left out of `{:?}`, which serves as a key of
/// types (class specializations by type parameter values).
#[derive(Clone, Default)]
pub struct Written(pub Option<std::rc::Rc<DataType>>);

impl std::fmt::Debug for Written {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("_")
    }
}

impl std::ops::Deref for Written {
    type Target = Option<std::rc::Rc<DataType>>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for Written {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

/// `typedef ty name dims;` (IEEE 1800-2017 6.18).
#[derive(Debug, Clone)]
pub struct Typedef {
    pub name: String,
    pub ty: DataType,
    /// unpacked dimensions, outermost first
    pub dims: Vec<Range>,
    /// a queue, dynamic or associative array type (then `dims` is empty), and the kinds of
    /// its elements' own (`typedef int q_t[$][$]`)
    pub heap: Vec<HeapKind>,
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

#[derive(Debug, Clone)]
pub struct Decl {
    pub dir: Option<Dir>,
    /// a net (not a variable): its net type
    pub is_net: bool,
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

#[derive(Debug, Clone)]
pub struct ParamDecl {
    pub local: bool,
    /// a `specparam` (not allowed in parameter values and generate conditions)
    pub spec: bool,
    /// a signed value without a type of its own (`parameter signed P = v`)
    pub signed: bool,
    /// the declared data type as written; None: the value's type (IEEE 1800-2017 6.20.2)
    pub ty: Option<DataType>,
    /// the unpacked dimensions of an array parameter's declarator (the type's own follow)
    pub unpacked: Vec<Range>,
    pub name: String,
    /// None: a parameter port without a default, which every instance must override
    pub value: Option<Expr>,
    pub line: Loc,
}

/// A class as an expression or type names it: `C`, `P::C`, a type parameter or typedef
/// `T` (`name`), and `C #(args)` with its parameter values as written (`args`: the
/// compiler makes the specialization where the name is used), then typedefs of the
/// class naming classes (`path`: `C #(args)::T`).
#[derive(Debug, Clone)]
pub struct ClassRef {
    pub name: String,
    pub args: Option<std::rc::Rc<Vec<Conn>>>,
    pub path: Vec<String>,
}

/// A specialization named in a module, package or class (`Item::SpecUse`), with the
/// typedefs of the blocks and subroutines around it (its arguments may name them).
#[derive(Debug, Clone)]
pub struct SpecUse {
    pub class: ClassRef,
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

#[derive(Debug, Clone)]
pub enum Conn {
    Positional(Option<Expr>),
    Named(String, Option<Expr>),
    /// SV `.*`
    Wildcard,
}

#[derive(Debug, Clone)]
pub struct Instance {
    pub name: String,
    pub dims: Vec<Range>,
    pub conns: Vec<Conn>,
    pub line: Loc,
}

#[derive(Debug, Clone)]
pub struct SubroutineDecl {
    pub name: String,
    pub is_task: bool,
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
    pub body: Stmt,
    pub line: Loc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcKind {
    Initial,
    Always,
    AlwaysComb,
    AlwaysFf,
    AlwaysLatch,
    Final,
}

#[derive(Debug, Clone)]
pub enum Item {
    Decl(Decl),
    Param(ParamDecl),
    /// `parameter type T = logic [7:0];` (`default` None: no default type)
    TypeParam { local: bool, name: String, default: Option<std::rc::Rc<DataType>>, line: Loc },
    /// a `specify` path delay: `(a, b *> q) = (rise, fall);` (conditions and edges ignored)
    /// `parallel`: a `=>` path between two whole terminals (the same width, 30.4.5)
    SpecPath { srcs: Vec<String>, dsts: Vec<String>, delay: Expr, parallel: bool, line: Loc },
    /// `defparam a.b.P = value;` (the target path includes the parameter name)
    Defparam { target: Vec<String>, value: Expr, line: Loc },
    /// `strength`: drive strength (strength0, strength1), levels 0 (highz) .. 7 (supply)
    ContAssign { delay: Option<Expr>, lhs: Expr, rhs: Expr, strength: Option<(u8, u8)>, line: Loc },
    Process { kind: ProcKind, body: Stmt, line: Loc },
    Instances { module: String, params: Vec<Conn>, insts: Vec<Instance>, line: Loc },
    Subroutine(SubroutineDecl),
    Class(std::rc::Rc<ClassDecl>),
    /// a specialization `C #(args)` the module or package names (made by the compiler
    /// before code is compiled: virtual calls see the classes that exist then; until they
    /// dispatch through tables, A3)
    SpecUse(SpecUse),
    GenFor { init_var: String, init: Expr, cond: Expr, step_var: String, step: Expr, name: Option<String>, items: Vec<Item>, line: Loc },
    /// `direct`: the whole block of an enclosing conditional (written without begin-end):
    /// its blocks are in the enclosing conditional's scope (IEEE 1800 27.5)
    GenIf { cond: Expr, then_items: Vec<Item>, then_name: Option<String>, else_items: Vec<Item>, else_name: Option<String>, direct: bool, line: Loc },
    GenCase { expr: Expr, arms: Vec<(Vec<Expr>, Option<String>, Vec<Item>)>, direct: bool, line: Loc },
    GenBlock { name: Option<String>, items: Vec<Item>, line: Loc },
    /// gate primitive: and/or/nand/nor/xor/xnor/not/buf
    /// `dims`: an array of gate instances, e.g. `buf b[7:0] (o, i);`
    Gate {
        kind: String,
        inst_name: Option<String>,
        dims: Option<Range>,
        terms: Vec<Expr>,
        strength: Option<(u8, u8)>,
        delay: Option<Expr>,
        line: Loc,
    },
    /// a concurrent assertion
    Assert(Box<ConcAssert>),
    /// an elaboration system task (IEEE 1800-2017 20.11): `$fatal`, `$error`, `$warning`,
    /// `$info` as an item, reported when its scope is elaborated
    ElabTask { name: String, args: Vec<Option<Expr>>, line: Loc },
    Typedef(std::rc::Rc<Typedef>),
}

/// A concurrent assertion (IEEE 1800-2017 16.14): `assert property`, `assume property`,
/// `cover property` or `cover sequence`. Its expressions are evaluated on sampled values
/// (16.5.1) at the ticks of `clock`.
#[derive(Debug, Clone)]
pub struct ConcAssert {
    pub kind: AssertKind,
    /// the assertion's label: a scope for its action blocks
    pub label: Option<String>,
    /// the clocking event: the property's own, else that of the default clocking
    pub clock: EventCtl,
    /// `disable iff (e)` (or `default disable iff`): evaluated on current values
    pub disable: Option<Expr>,
    pub prop: Property,
    pub pass: Stmt,
    /// the fail action; the default reports an error
    pub fail: Stmt,
    pub line: Loc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssertKind {
    Assert,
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
    Not(Box<Property>),
    And(Box<Property>, Box<Property>),
    Or(Box<Property>, Box<Property>),
    /// `ante |-> cons`, `ante |=> cons` (`next`)
    Implies { ante: Sequence, next: bool, cons: Box<Property> },
    /// `if (e) p [else q]`
    If(Expr, Box<Property>, Option<Box<Property>>),
}

/// A number of clock ticks `[lo:hi]` (`##`, repetitions): `hi` None is `lo` alone; `$` is
/// `unbounded`. The bounds are constant expressions.
#[derive(Debug, Clone)]
pub struct Cycles {
    pub lo: Expr,
    pub hi: Option<Expr>,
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
    Or(Box<Sequence>, Box<Sequence>),
    And(Box<Sequence>, Box<Sequence>),
    Intersect(Box<Sequence>, Box<Sequence>),
    /// `b throughout s`
    Throughout(Expr, Box<Sequence>),
    /// `s within t`
    Within(Box<Sequence>, Box<Sequence>),
}

/// A class declaration. Inside its methods, the class's properties and methods (also
/// inherited ones) are reached through `this` (`ExprKind::Member(this, p)`,
/// `ExprKind::MethodCall(this, m, ..)`); `super` names `this` as the base class.
#[derive(Debug, Clone)]
pub struct ClassDecl {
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
    pub line: Loc,
}

/// `constraint name { items }`.
#[derive(Debug, Clone)]
pub struct Constraint {
    pub name: String,
    pub static_: bool,
    pub items: Vec<CItem>,
    pub line: Loc,
}

/// A constraint item (IEEE 1800-2017 18.5).
#[derive(Debug, Clone)]
pub enum CItem {
    /// an expression that must be true (`soft`: unless it conflicts with others)
    Expr { soft: bool, e: Expr },
    /// `e inside {set}`: values and ranges `[lo:hi]`
    Inside { soft: bool, e: Expr, set: Vec<(Expr, Option<Expr>)> },
    /// `e dist {items}`
    Dist { soft: bool, e: Expr, items: Vec<DistItem> },
    /// `guard -> items`
    Implies(Expr, Vec<CItem>),
    /// `if (cond) items else items`
    If(Expr, Vec<CItem>, Vec<CItem>),
    /// `foreach (arr[i, j]) items`
    Foreach { arr: Expr, vars: Vec<Option<String>>, items: Vec<CItem> },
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
    pub lo: Expr,
    pub hi: Option<Expr>,
    pub per_value: bool,
    pub weight: Expr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Any,
    Pos,
    Neg,
}

#[derive(Debug, Clone)]
pub enum EventCtl {
    Star,
    List(Vec<(Edge, Expr)>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    All,
    Any,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseKind {
    Case,
    CaseZ,
    CaseX,
}

#[derive(Debug, Clone)]
pub enum Timing {
    Delay(Expr),
    Event(EventCtl),
    /// intra-assignment `repeat (n) @(ev)`
    Repeat(Expr, EventCtl),
}

#[derive(Debug, Clone)]
pub enum Stmt {
    Null,
    /// `fork`: Some(join kind) for fork ... join / join_any / join_none
    /// `imports`: packages imported in the block (`P`: all its names, `P::x`: one name)
    /// `params`: parameters declared in the block (local to it)
    Block { name: Option<String>, decls: Vec<Decl>, imports: Vec<String>, params: Vec<LocalConst>, typedefs: Vec<std::rc::Rc<Typedef>>, stmts: Vec<Stmt>, fork: Option<Join> },
    Assign { lhs: Expr, rhs: Expr, nonblocking: bool, timing: Option<Timing>, line: Loc },
    If { cond: Expr, then_s: Box<Stmt>, else_s: Option<Box<Stmt>>, line: Loc },
    /// `if (a &&& e matches p ...) then else` (IEEE 1800-2017 12.6.2): the parts of the
    /// condition, left to right; the pattern variables are visible in `then_s`
    IfMatches { cond: Vec<CondPart>, then_s: Box<Stmt>, else_s: Option<Box<Stmt>>, line: Loc },
    /// `case (e) matches` (12.6.1): the first item whose pattern matches and whose guard
    /// holds runs, else `default`; `unique`: `priority` (no item matching is reported;
    /// `unique case ... matches` is not supported)
    CaseMatches { kind: CaseKind, unique: bool, expr: Expr, items: Vec<MatchItem>, default: Option<Box<Stmt>>, line: Loc },
    Case { kind: CaseKind, expr: Expr, arms: Vec<(Vec<Expr>, Stmt)>, default: Option<Box<Stmt>>, line: Loc },
    For { init: Box<Stmt>, cond: Expr, step: Box<Stmt>, body: Box<Stmt>, line: Loc },
    While { cond: Expr, body: Box<Stmt>, line: Loc },
    DoWhile { cond: Expr, body: Box<Stmt>, line: Loc },
    Repeat { count: Expr, body: Box<Stmt>, line: Loc },
    Forever { body: Box<Stmt>, line: Loc },
    Timed { timing: Timing, body: Box<Stmt>, line: Loc },
    Wait { cond: Expr, body: Box<Stmt>, line: Loc },
    SysTask { name: String, args: Vec<Option<Expr>>, line: Loc },
    TaskCall { name: String, args: Vec<Expr>, line: Loc },
    /// a method call as a statement (a task, or a function whose result is not used)
    MethodCall { obj: Expr, name: String, args: Vec<Expr>, line: Loc },
    /// `C::m(args);`: a static method call as a statement
    StaticCall { class: ClassRef, name: String, args: Vec<Expr>, line: Loc },
    Disable { name: String, line: Loc },
    /// `force lhs = rhs` (`rhs` None: `release lhs`)
    Force { lhs: Expr, rhs: Option<Expr>, line: Loc },
    /// `-> e`, `->> e` (nonblocking: in the NBA region)
    /// `-> e` / `->> e`: a module's event (a name) or an event property
    Trigger { target: Expr, nonblocking: bool, line: Loc },
    Return { value: Option<Expr>, line: Loc },
    Break { line: Loc },
    Continue { line: Loc },
    /// `void'(f(...))`: a function call whose value is not used; also an array method with
    /// `with` called as a statement (`q.sort with (e);`)
    Discard { e: Expr, line: Loc },
    /// `wait fork`: until the fork branches the process started have ended
    WaitFork { line: Loc },
    /// `foreach (array[i, j])` over an array the compiler resolves (a member, an element, a
    /// name declared elsewhere): one loop per named variable (None: a skipped dimension)
    Foreach { array: Expr, vars: Vec<Option<String>>, body: Box<Stmt>, line: Loc },
    /// a deferred immediate assertion (IEEE 1800-2017 16.4): the condition is evaluated
    /// here, the action runs in the Reactive region (`#0`) or the Postponed region (`final`)
    /// of the time step, once for the last evaluation in it
    Deferred { final_: bool, cover: bool, cond: Expr, pass: Box<Stmt>, fail: Box<Stmt>, line: Loc },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    Plus,
    Neg,
    Not,
    LNot,
    RedAnd,
    RedOr,
    RedXor,
    RedNand,
    RedNor,
    RedXnor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    And,
    Or,
    Xor,
    Xnor,
    LAnd,
    LOr,
    Eq,
    Ne,
    CaseEq,
    CaseNe,
    WildEq,
    WildNe,
    /// an `inside` set's value test (IEEE 1800-2017 11.4.13): `==?` of integral operands,
    /// `==` of others (strings, reals)
    InsideEq,
    Lt,
    Le,
    Gt,
    Ge,
    Shl,
    Shr,
    AShl,
    AShr,
}

/// An expression with where it starts (`Loc::NONE`: synthesized, no location of its own).
#[derive(Clone)]
pub struct Expr {
    pub kind: ExprKind,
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
            K::Num(_) | K::Real(_) | K::Str(_) | K::Ident(_) | K::Hier(_) | K::Type(_) | K::Null | K::EmptyArg | K::Last | K::ClassMember { .. } => {}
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
            K::Concat(v) | K::Call(_, v) | K::SysCall(_, v) | K::New(v) | K::NewTyped(_, v) | K::StaticCall(_, _, v) => v.iter_mut().for_each(f),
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
            K::Num(_) | K::Real(_) | K::Str(_) | K::Ident(_) | K::Hier(_) | K::Type(_) | K::Null | K::EmptyArg | K::Last | K::ClassMember { .. } => {}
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
            K::Concat(v) | K::Call(_, v) | K::SysCall(_, v) | K::New(v) | K::NewTyped(_, v) | K::StaticCall(_, _, v) => v.iter().for_each(f),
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

#[derive(Debug, Clone)]
pub enum ExprKind {
    Num(Number),
    Real(f64),
    Str(String),
    Ident(String),
    /// hierarchical a.b.c
    Hier(Vec<String>),
    Index(Box<Expr>, Box<Expr>),
    /// [msb:lsb]
    Range(Box<Expr>, Box<Expr>, Box<Expr>),
    /// [base +: width] (up=true) or [base -: width]
    IndexedRange(Box<Expr>, Box<Expr>, Box<Expr>, bool),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    Concat(Vec<Expr>),
    Repl(Box<Expr>, Vec<Expr>),
    Call(String, Vec<Expr>),
    SysCall(String, Vec<Expr>),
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
    ArrayWith { arr: Box<Expr>, method: String, depth: usize, with: Box<Expr> },
    /// `obj.randomize(vars) with {constraints}` (IEEE 1800-2017 18.6, 18.7): obj None: of
    /// `this` (in a method), or `std::randomize(vars)` of variables (`std`); `vars`: the
    /// properties (variables) to randomize, all `rand` ones if empty; a 32-bit value, 1 on
    /// success
    /// Names in `vars` and `with` are as written (the compiler binds those the object has to
    /// it, IEEE 1800-2017 18.7; `local::x` is the caller's `x`); `only`: `with (a, b)`, only
    /// these names are the object's (18.7.1)
    Randomize { obj: Option<Box<Expr>>, vars: Vec<Expr>, with: Option<Vec<CItem>>, std: bool, only: Option<Vec<String>> },
    /// `$` in an index of a queue: its last index
    Last,
    /// `++x` / `x--` in an expression: assigns `x` and gives the new (prefix) or old value
    IncDec { prefix: bool, inc: bool, e: Box<Expr> },
    /// `(lhs = rhs)` in an expression (IEEE 1800-2017 11.3.6; `(a += b)` has `a + b` as
    /// `rhs`): assigns lhs (blocking) and gives its new value
    AssignExpr { lhs: Box<Expr>, rhs: Box<Expr> },
    /// `T::x` through a type parameter `T` (a class, known per specialization), `C #(..)::x`
    /// of a specialization: a static property or a constant of the class (`T::f()` is a
    /// `StaticCall` of `T`)
    ClassMember { class: ClassRef, name: String },
    /// a streaming concatenation (IEEE 1800-2017 11.4.14): `{>> {items}}` (the items as a
    /// stream), `{<< slice {items}}` (blocks of `slice` bits, a constant or a type, from the
    /// right end in reverse order; default 1)
    Stream { left: bool, slice: Option<Box<Expr>>, items: Vec<Expr> },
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
    Expr(Expr),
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
    pub pattern: MatchPattern,
    pub guard: Option<Expr>,
    pub body: Stmt,
    pub line: Loc,
}

/// An item of an assignment pattern.
#[derive(Debug, Clone)]
pub enum PatItem {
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
