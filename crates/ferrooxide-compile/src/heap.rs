//! Queues, dynamic and associative arrays (IEEE 1800 7.5, 7.8, 7.10): a variable holds the
//! 64-bit handle of an object on the simulator's heap (0: the empty array). Each variable owns its object: an
//! assignment of another variable's array copies it, one of a new array (`new[n]`, a
//! concatenation, a slice) takes it over, and the target's old object is freed. Element
//! writes and the methods change the object in place (`Instr::Heap`) and wake the waiters on
//! the variable. A class property can hold an array too: its handle is read into a temporary,
//! changed there and written back to the object (`DynArr`).

use crate::stmt::Lhs;
use crate::types::{DynKind, Elem, Leaf, Packed, Type};
use crate::*;
use ferrooxide_rt::{AssocOp, HeapOp, KeyKind, StoreMode, StrOp};

/// Methods of queues, dynamic and associative arrays.
const METHODS: &[&str] = &[
    "size", "push_back", "push_front", "pop_back", "pop_front", "insert", "delete", "num", "exists", "first", "last", "next",
    "prev", // the array manipulation methods (arrmeth.rs)
    "sum", "product", "and", "or", "xor", "find", "find_index", "find_first", "find_first_index", "find_last",
    "find_last_index", "min", "max", "unique", "unique_index", "sort", "rsort", "reverse", "shuffle",
];

/// Methods of associative arrays that step through the keys.
const KEY_STEPS: &[&str] = &["first", "last", "next", "prev"];

/// A queue, dynamic or associative array named by an expression, ready for `Instr::Heap` /
/// `Instr::Assoc`: `slot` holds its handle.
#[derive(Clone, Copy)]
pub(crate) struct DynArr {
    /// the slot of its handle
    pub slot: u32,
    /// its kind
    pub kind: DynKind,
    /// its element type
    pub elem: Elem,
    /// where its handle lives
    home: DynHome,
}

/// Where the handle of a `DynArr` lives.
#[derive(Clone, Copy)]
enum DynHome {
    /// a variable
    Sig(u32),
    /// the property at bit `off` of the object whose handle is in slot `h`
    Prop {
        /// the slot of the object's handle
        h: u32,
        /// the property's bit offset
        off: u32,
    },
    /// a temporary copy of a fixed-size array (`arrmeth.rs`) whose leftmost element has
    /// index `left`, the indexes descending to the right (`desc`)
    Temp {
        /// the index of the leftmost element
        left: i64,
        /// the indexes descend to the right
        desc: bool,
    },
    /// an element of another array: `Sigs::outers[i]` (that array and the slot of the
    /// element's index or key)
    Elem(u32),
    /// a member of an unpacked struct value: `Sigs::member_homes[i]` (the member select and
    /// its scope); the slot holds a copy, stored back into the member
    Member(u32),
}

impl DynArr {
    /// A temporary queue of `elem` in `slot`, a copy of a fixed-size array (see
    /// `DynHome::Temp`).
    pub(crate) fn temp(slot: u32, elem: Elem, left: i64, desc: bool) -> DynArr {
        DynArr { slot, kind: DynKind::Queue(0), elem, home: DynHome::Temp { left, desc } }
    }

    /// The index of the copied array's leftmost element and whether indexes descend (None:
    /// the array's own indexes, from 0).
    pub(crate) fn index_map(&self) -> Option<(i64, bool)> {
        match self.home {
            DynHome::Temp { left, desc } => Some((left, desc)),
            _ => None,
        }
    }
}

impl<'a> Compiler<'a> {
    /// The element type of a declaration of kind `kind`, `w` bits wide.
    pub(crate) fn elem_of(kind: NetKind, w: u32, signed: bool) -> Elem {
        let leaf = match kind {
            NetKind::Real => Leaf::Real,
            NetKind::String => Leaf::Str,
            _ => Leaf::Bits,
        };
        let two_state = matches!(kind, NetKind::Bit) || matches!(kind, NetKind::Int(n) if n > 0);
        let w = if leaf == Leaf::Bits { w } else { 64 };
        Elem { w, signed: signed || leaf == Leaf::Real, leaf, two_state, class: NONE, nested: NONE }
    }

    /// `elem_of` for a declaration of data type `ty` (a class: its handles).
    pub(crate) fn elem_for(&self, kind: NetKind, w: u32, signed: bool, class: Option<&str>, sid: usize) -> R<Elem> {
        if kind != NetKind::Class {
            return Ok(Self::elem_of(kind, w, signed));
        }
        let c = self.class_named(class.unwrap_or_default(), sid)?;
        Ok(Elem { w: 64, signed: false, leaf: Leaf::Bits, two_state: true, class: c, nested: NONE })
    }

    /// `elem`, or for an array of arrays of the kinds `inner` (`Declarator::inner`) the
    /// handle of such an array (of such arrays ...) of `elem`.
    pub(crate) fn nest_elem(&mut self, mut elem: Elem, inner: &[HeapKind], sid: usize) -> R<Elem> {
        for h in inner.iter().rev() {
            let kind = self.dyn_kind(h, sid)?;
            self.sigs.nested.push((kind, elem));
            let nested = self.sigs.nested.len() as u32 - 1;
            elem = Elem { w: 64, signed: false, leaf: Leaf::Bits, two_state: true, class: NONE, nested };
        }
        Ok(elem)
    }

    /// The type of an element value (an array of arrays: an array).
    pub(crate) fn elem_type(&self, elem: Elem) -> Type {
        match self.inner_arr(elem) {
            Some((kind, elem)) => Type::Dyn { kind, elem },
            None => elem.ty(),
        }
    }

    /// The kind and element type of the arrays that are the elements of an array of `elem`
    /// (None: they are no arrays).
    pub(crate) fn inner_arr(&self, elem: Elem) -> Option<(DynKind, Elem)> {
        (elem.nested != NONE).then(|| self.sigs.nested[elem.nested as usize])
    }

    /// Declare `name` in scope `sid` as a queue (or dynamic array) of `elem` (full name
    /// `full`): a 64-bit handle, the empty array.
    pub(crate) fn new_dyn(&mut self, full: String, name: &str, elem: Elem, h: &HeapKind, sid: usize) -> R<u32> {
        let kind = self.dyn_kind(h, sid)?;
        let s = self.new_dyn_kind(full, name, elem, kind, sid);
        // (a key of a struct, enum or class type: the type of `foreach`'s loop variable)
        if let HeapKind::Assoc(Some(k)) = h {
            if self.typed_key(k, sid) {
                self.sigs.assoc_keys.insert(s, (k.clone(), sid));
            }
        }
        Ok(s)
    }

    /// Key type `k` (in scope `sid`) is a struct, enum or class type.
    pub(crate) fn typed_key(&mut self, k: &DataType, sid: usize) -> bool {
        let line = self.line;
        let r = self.resolve_dt(k, sid);
        self.line = line;
        r.is_ok_and(|r| r.packed.fields.is_some() || r.packed.enum_names.is_some() || matches!(r.ty, Type::Class(_)))
    }

    /// The kind of an array dimension (an associative array's key type evaluated in `sid`).
    pub(crate) fn dyn_kind(&mut self, h: &HeapKind, sid: usize) -> R<DynKind> {
        Ok(match h {
            HeapKind::Queue(None) => DynKind::Queue(0),
            HeapKind::Queue(Some(max)) => {
                // `[$:N]`: at most N + 1 elements
                if !self.is_const(max, sid) {
                    return self.err("queue bound must be constant.");
                }
                let c = self.const_eval(max, sid)?;
                match c.to_i64() {
                    None => return self.err("queue bound must be defined."),
                    Some(v) if v < 0 => return self.err(format!("queue bound must be positive ({v}).")),
                    Some(v) => DynKind::Queue(v as u32 + 1),
                }
            }
            HeapKind::Dynamic => DynKind::Darray,
            // `[*]`: integer keys
            HeapKind::Assoc(None) => DynKind::Assoc(KeyKind::Int { w: 64, signed: false }),
            HeapKind::Assoc(Some(k)) => {
                let r = self.resolve_dt(k, sid)?;
                if !r.unpacked.is_empty() || !r.heap.is_empty() || r.ty == Type::Real {
                    return self.err("this associative array key type is not supported");
                }
                if r.ty == Type::Str {
                    return Ok(DynKind::Assoc(KeyKind::Str));
                }
                let w = r.packed.width();
                if w < 1 {
                    return self.err("an associative array key type without bits");
                }
                if r.packed.fields.as_ref().is_some_and(|f| !f.packed) {
                    // an unpacked struct: its value, the contents of its array members
                    let mut offs = Vec::new();
                    crate::types::array_members(&r.packed, 0, &mut offs);
                    let layout = self.prog.key_layouts.len() as u32;
                    self.prog.key_layouts.push(offs.into_iter().map(|o| o as u32).collect());
                    self.sigs.key_types.push(r.packed.clone());
                    return Ok(DynKind::Assoc(KeyKind::Value { w: w as u32, layout }));
                }
                let signed = match r.ty {
                    Type::Vec { signed, .. } => signed,
                    _ => r.packed.signed,
                };
                DynKind::Assoc(KeyKind::Int { w: w as u32, signed })
            }
        })
    }

    /// `new_dyn` of a known kind.
    pub(crate) fn new_dyn_kind(&mut self, full: String, name: &str, elem: Elem, kind: DynKind, sid: usize) -> u32 {
        let s = self.new_var(full, 64, false);
        let slot = self.sig(s).slot as usize;
        self.prog.mem[slot] = 0;
        self.prog.mem[slot + 1] = 0;
        self.sigs.types[s as usize] = Type::Dyn { kind, elem };
        if let DynKind::Assoc(KeyKind::Str) = kind {
            self.intern(b"");
        }
        self.sigs.has_dyn = true;
        if elem.leaf == Leaf::Str {
            self.intern(b"");
        }
        self.scopes[sid].syms.insert(name.to_string(), Sym::Sig(s));
        s
    }

    /// A heap operation on an array that is no variable's (a new or copied one).
    pub(crate) fn heap_op(&mut self, op: HeapOp, d: u32, a: u32, b: u32, c: u32, elem: Elem) {
        self.heap_op_t(op, d, a, b, c, elem, DynKind::Darray);
    }

    #[allow(clippy::too_many_arguments)] // the operands of one instruction
    /// Emit a heap operation on an array of kind `kind` with `elem` elements.
    fn heap_op_t(&mut self, op: HeapOp, d: u32, a: u32, b: u32, c: u32, elem: Elem, kind: DynKind) {
        let ek = match elem.leaf {
            Leaf::Bits => rt::ElemKind::Vec,
            Leaf::Real => rt::ElemKind::Real,
            Leaf::Str => rt::ElemKind::Str,
        };
        let (queue, bound) = match kind {
            DynKind::Queue(b) => (true, b),
            _ => (false, 0),
        };
        let t = rt::HeapTy { elem: ek, queue, bound, x: elem.x() };
        let at = self.loc_id();
        self.emit(Instr::Heap { op, d, a, b, c, w: elem.w, t, at });
    }

    /// d (64 bits) = a reference to element `i` of queue or dynamic array `arr`
    /// (`HeapOp::Ref`).
    pub(crate) fn elem_ref(&mut self, arr: &Expr, i: &Expr, d: u32, sid: usize) -> R<()> {
        let Some(a) = self.dyn_arr(arr, sid)? else { return self.err("not a queue or dynamic array") };
        let ix = self.dyn_index(arr, i, sid)?;
        self.arr_op(&a, HeapOp::Ref, d, ix, NONE);
        Ok(())
    }

    /// A copy of the array whose handle is in slot `h`: the slot of the new handle.
    pub(crate) fn dyn_copy(&mut self, h: u32, kind: DynKind, elem: Elem) -> u32 {
        // (also for an associative array)
        let d = self.tmp(64);
        self.heap_op_t(HeapOp::Copy, d, h, NONE, NONE, elem, kind);
        d
    }

    /// A heap operation on array `a`.
    fn arr_op(&mut self, a: &DynArr, op: HeapOp, d: u32, b: u32, c: u32) {
        self.heap_op_t(op, d, a.slot, b, c, a.elem, a.kind);
    }

    /// A property of a class object holding a queue, dynamic or associative array
    /// (`obj.q`): (the handle expression, the property's offset, kind and element type).
    fn dyn_prop<'e>(&mut self, e: &'e Expr, sid: usize) -> R<Option<(&'e Expr, u32, DynKind, Elem)>> {
        if self.classes.list.is_empty() {
            return Ok(None);
        }
        let ExprKind::Member(b, m) = &e.kind else { return Ok(None) };
        let Some(c) = self.handle_class(b, sid)? else { return Ok(None) };
        // (a constant, or a method called without parentheses)
        let is_prop = self.classes.list[c as usize].props.iter().any(|p| p.name == *m);
        // (or a static property)
        if self.class_const(c, m).is_some() || (!is_prop && (self.find_method(c, m).is_some() || self.static_of_class(c, m, sid, false).is_some())) {
            return Ok(None);
        }
        let p = self.prop(c, m)?;
        Ok(match p.ty {
            Type::Dyn { kind, elem } => Some((&**b, p.off, kind, elem)),
            _ => None,
        })
    }

    /// The array `e` names (a variable or a property), None if it names none. A property's
    /// handle is read into a temporary; `dyn_done` writes it back after a change.
    pub(crate) fn dyn_arr(&mut self, e: &Expr, sid: usize) -> R<Option<DynArr>> {
        // an element of an array of arrays: its handle in a temporary, written back by
        // `dyn_done`
        if let ExprKind::Index(a, i) = &e.kind {
            if let Some((okind, oelem)) = self.dyn_arr_type(a, sid)? {
                if let Some((kind, elem)) = self.inner_arr(oelem) {
                    let ix = match okind {
                        DynKind::Assoc(key) => self.key_value(i, key, sid)?,
                        _ => self.dyn_index(a, i, sid)?,
                    };
                    let outer = self.dyn_arr(a, sid)?.unwrap();
                    let slot = self.tmp(64);
                    match Self::assoc_key(&outer) {
                        Some(key) => self.assoc_op(AssocOp::Get, slot, outer.slot, ix, NONE, outer.elem, key),
                        None => self.arr_op(&outer, HeapOp::Get, slot, ix, NONE),
                    }
                    self.sigs.outers.push((outer, ix));
                    let home = DynHome::Elem(self.sigs.outers.len() as u32 - 1);
                    return Ok(Some(DynArr { slot, kind, elem, home }));
                }
            }
        }
        if let Some((s, elem)) = self.dyn_var(e, sid) {
            let kind = match self.sig_type(s) {
                Type::Dyn { kind, .. } => kind,
                _ => DynKind::Darray,
            };
            return Ok(Some(DynArr { slot: self.sig(s).slot, kind, elem, home: DynHome::Sig(s) }));
        }
        // a member of a struct: a copy of its array (other copies of the struct may hold the
        // same handle), stored back by `dyn_done`
        if let Some(Type::Dyn { kind, elem }) = self.member_type(e, sid) {
            let n = self.lv_norm(e, sid).unwrap();
            let h = self.expr(&n, sid, 64, false)?;
            let slot = self.dyn_copy(h, kind, elem);
            self.sigs.member_homes.push((e.clone(), sid));
            let home = DynHome::Member(self.sigs.member_homes.len() as u32 - 1);
            return Ok(Some(DynArr { slot, kind, elem, home }));
        }
        let Some((b, off, kind, elem)) = self.dyn_prop(e, sid)? else { return Ok(None) };
        let h = self.handle_value(b, sid)?;
        let slot = self.tmp(64);
        self.emit(Instr::Obj { op: rt::ObjOp::Get, d: slot, a: h, b: NONE, off, w: 64 });
        Ok(Some(DynArr { slot, kind, elem, home: DynHome::Prop { h, off } }))
    }

    /// After array `a` changed: wake the variable's waiters, or write the property's handle
    /// back (an empty array gets an object when it changes).
    pub(crate) fn dyn_done(&mut self, a: &DynArr) -> R<()> {
        match a.home {
            DynHome::Sig(s) => {
                self.emit(Instr::Touch { sig: s, old: None });
                if let Some(&h) = self.sigs.ref_homes.get(&s) {
                    self.emit(Instr::Touch { sig: h, old: None });
                }
            }
            DynHome::Prop { h, off } => {
                self.emit(Instr::Obj { op: rt::ObjOp::Set, d: NONE, a: h, b: a.slot, off, w: 64 });
            }
            DynHome::Temp { .. } => {}
            DynHome::Elem(i) => {
                // (an assoc. array gets the key when its element changes)
                let (outer, ix) = self.sigs.outers[i as usize];
                match Self::assoc_key(&outer) {
                    Some(key) => self.assoc_op(AssocOp::Set, NONE, outer.slot, ix, a.slot, outer.elem, key),
                    None => self.arr_op(&outer, HeapOp::Set, NONE, ix, a.slot),
                }
                self.dyn_done(&outer)?;
            }
            DynHome::Member(i) => {
                let (e, sid) = self.sigs.member_homes[i as usize].clone();
                self.store_value(&crate::stmt::Lhs::Expr(&e, sid), a.slot, 64, StoreMode::Blocking)?;
            }
        }
        Ok(())
    }

    /// `base.m` / `base.m(args)` where `base` is an array and `m` one of its methods:
    /// (base, method, arguments).
    pub(crate) fn dyn_method_expr<'e>(&mut self, e: &'e Expr, sid: usize) -> R<Option<(Expr, &'e str, &'e [Expr])>> {
        let (o, m, args): (&Expr, &str, &[Expr]) = match &e.kind {
            ExprKind::MethodCall(o, m, args) => (o, m, args),
            ExprKind::Member(o, m) => (o, m, &[]),
            ExprKind::Call(name, args) => match self.dyn_method(name, sid) {
                Some((base, _, _, m)) => {
                    let m = &name[name.len() - m.len()..];
                    return Ok(Some((base, m, args)));
                }
                None => return Ok(None),
            },
            _ => return Ok(None),
        };
        if !METHODS.contains(&m) || self.dyn_arr_type(o, sid)?.is_none() {
            return Ok(None);
        }
        Ok(Some((o.clone(), m, args)))
    }

    /// The current source location for run-time warnings (`Program::locs`).
    pub(crate) fn loc_id(&mut self) -> u32 {
        let l = self.loc().to_string();
        if self.prog.locs.last() != Some(&l) {
            self.prog.locs.push(l);
        }
        self.prog.locs.len() as u32 - 1
    }

    #[allow(clippy::too_many_arguments)] // the operands of one instruction
    /// Emit an operation on an associative array with keys of kind `key`.
    fn assoc_op(&mut self, op: AssocOp, d: u32, a: u32, b: u32, c: u32, elem: Elem, key: KeyKind) {
        let at = if op == AssocOp::Get { self.loc_id() } else { 0 };
        self.emit(Instr::Assoc { op, d, a, b, c, w: elem.w, key, x: elem.x(), at });
    }

    /// The key type of associative array `a` (None: not one).
    fn assoc_key(a: &DynArr) -> Option<KeyKind> {
        match a.kind {
            DynKind::Assoc(k) => Some(k),
            _ => None,
        }
    }

    /// A key of an associative array: the slot of its value.
    fn key_value(&mut self, e: &Expr, key: KeyKind, sid: usize) -> R<u32> {
        match key {
            KeyKind::Str => self.str_expr(e, sid),
            KeyKind::Int { w, signed } => self.expr(e, sid, w, signed),
            KeyKind::Value { w, layout } => {
                // (an assignment pattern has the key's type)
                let t = self.sigs.key_types[layout as usize].clone();
                match self.with_target(e, Some(&t), sid)? {
                    Some(p) => self.expr(&p, sid, w, false),
                    None => self.expr(e, sid, w, false),
                }
            }
        }
    }

    /// The width of a key of kind `key` (a string key: its handle).
    fn key_width(key: KeyKind) -> u32 {
        match key {
            KeyKind::Str => 64,
            KeyKind::Int { w, .. } | KeyKind::Value { w, .. } => w,
        }
    }

    /// The queue or dynamic array variable a name refers to: (signal, element type).
    pub(crate) fn dyn_var(&self, e: &Expr, sid: usize) -> Option<(u32, Elem)> {
        let sym = match &e.kind {
            ExprKind::Ident(n) => self.lookup(n, sid)?,
            ExprKind::Hier(p) => self.lookup_hier(p, sid)?,
            _ => return None,
        };
        match sym {
            Sym::Sig(s) => match self.sig_type(s) {
                Type::Dyn { elem, .. } => Some((s, elem)),
                _ => None,
            },
            _ => None,
        }
    }

    /// `base.method` of a call name whose base is a queue or dynamic array: (base, signal,
    /// element type, method).
    pub(crate) fn dyn_method<'n>(&self, name: &'n str, sid: usize) -> Option<(Expr, u32, Elem, &'n str)> {
        let (base, m) = name.rsplit_once('.')?;
        if !METHODS.contains(&m) {
            return None;
        }
        let parts: Vec<String> = base.split('.').map(String::from).collect();
        let e: Expr = if parts.len() == 1 { ExprKind::Ident(parts[0].clone()) } else { ExprKind::Hier(parts) }.into();
        let (s, elem) = self.dyn_var(&e, sid)?;
        Some((e, s, elem, m))
    }

    /// `q.size` without parentheses as a call.
    pub(crate) fn dyn_hier_call(&self, e: &Expr, sid: usize) -> Option<Expr> {
        let ExprKind::Hier(p) = &e.kind else { return None };
        let name = p.join(".");
        self.dyn_method(&name, sid)?;
        Some(ExprKind::Call(name, vec![]).into())
    }

    /// The kind and element type of the array `e` names, without code.
    pub(crate) fn dyn_arr_type(&mut self, e: &Expr, sid: usize) -> R<Option<(DynKind, Elem)>> {
        if let ExprKind::Index(a, _) = &e.kind {
            if let Some((_, oelem)) = self.dyn_arr_type(a, sid)? {
                return Ok(self.inner_arr(oelem));
            }
        }
        if let Some((s, _)) = self.dyn_var(e, sid) {
            if let Type::Dyn { kind, elem } = self.sig_type(s) {
                return Ok(Some((kind, elem)));
            }
        }
        if let Some(Type::Dyn { kind, elem }) = self.member_type(e, sid) {
            return Ok(Some((kind, elem)));
        }
        Ok(self.dyn_prop(e, sid)?.map(|(_, _, k, el)| (k, el)))
    }

    /// The type of an element read, a method call or a slice of a queue or dynamic array.
    pub(crate) fn dyn_type_of(&mut self, e: &Expr, sid: usize) -> R<Option<Type>> {
        match &e.kind {
            ExprKind::Index(a, _) => Ok(self.dyn_arr_type(a, sid)?.map(|(_, el)| self.elem_type(el))),
            ExprKind::Range(a, ..) => Ok(self.dyn_arr_type(a, sid)?.map(|(kind, elem)| Type::Dyn { kind, elem })),
            _ => {
                if let Some(am) = self.arr_method(e, sid)? {
                    return self.arr_method_type(&am, sid).map(Some);
                }
                let Some((base, m, _)) = self.dyn_method_expr(e, sid)? else { return Ok(None) };
                let Some((_, elem)) = self.dyn_arr_type(&base, sid)? else { return Ok(None) };
                Ok(Some(match m {
                    "size" | "num" | "exists" => Type::vec(32, true),
                    m if KEY_STEPS.contains(&m) => Type::vec(32, true),
                    "pop_back" | "pop_front" => elem.ty(),
                    _ => return self.err(format!("'{m}' gives no value")),
                }))
            }
        }
    }

    /// `e` with `$` replaced by the last index of the queue `q`.
    fn subst_last(e: &Expr, q: &Expr) -> Expr {
        let b = |x: &Expr| Box::new(Self::subst_last(x, q));
        match &e.kind {
            ExprKind::Last => {
                let size = match &q.kind {
                    ExprKind::Ident(n) => ExprKind::Call(format!("{n}.size"), vec![]),
                    ExprKind::Hier(p) => ExprKind::Call(format!("{}.size", p.join(".")), vec![]),
                    q => ExprKind::MethodCall(Box::new(q.clone().into()), "size".into(), vec![]),
                };
                ExprKind::Binary(BinOp::Sub, Box::new(size.into()), Box::new(ExprKind::Num(ferrooxide_front::ast::dec(1)).into())).into()
            }
            ExprKind::Unary(op, a) => ExprKind::Unary(*op, b(a)).into(),
            ExprKind::Binary(op, x, y) => ExprKind::Binary(*op, b(x), b(y)).into(),
            ExprKind::Cond(c, x, y) => ExprKind::Cond(b(c), b(x), b(y)).into(),
            e => e.clone().into(),
        }
    }

    /// An index of queue `q` (`$`: its last index) as a 32-bit signed value.
    fn dyn_index(&mut self, q: &Expr, i: &Expr, sid: usize) -> R<u32> {
        let i = Self::subst_last(i, q);
        self.expr(&i, sid, 32, true)
    }

    /// An element read or a method call of a queue or dynamic array: the slot of the value
    /// (an element as stored: `elem.w` bits, a real's bits, a string handle) and its type.
    pub(crate) fn dyn_value(&mut self, e: &Expr, sid: usize) -> R<Option<(u32, Type)>> {
        self.at(e.line, |c| c.dyn_value_here(e, sid))
    }

    /// (`dyn_value`, at the expression's location)
    fn dyn_value_here(&mut self, e: &Expr, sid: usize) -> R<Option<(u32, Type)>> {
        if let Some(am) = self.arr_method(e, sid)? {
            if crate::arrmeth::REDUCE.contains(&am.m.as_str()) {
                return self.arr_reduce(&am, sid).map(Some);
            }
            let t = self.arr_method_type(&am, sid)?;
            return Ok(Some((self.arr_locate(&am, sid)?, t)));
        }
        if let ExprKind::Index(a, i) = &e.kind {
            if self.dyn_arr_type(a, sid)?.is_none() {
                return Ok(None);
            }
            // (the index first: a property's handle is read last)
            let ix = match self.dyn_arr_type(a, sid)? {
                Some((DynKind::Assoc(key), _)) => self.key_value(i, key, sid)?,
                _ => self.dyn_index(a, i, sid)?,
            };
            let arr = self.dyn_arr(a, sid)?.unwrap();
            let elem = arr.elem;
            let d = self.tmp(elem.w);
            match Self::assoc_key(&arr) {
                Some(key) => self.assoc_op(AssocOp::Get, d, arr.slot, ix, NONE, elem, key),
                None => self.arr_op(&arr, HeapOp::Get, d, ix, NONE),
            }
            // an array element of an array of arrays: a copy (arrays are values)
            if let Some((kind, inner)) = self.inner_arr(elem) {
                return Ok(Some((self.dyn_copy(d, kind, inner), Type::Dyn { kind, elem: inner })));
            }
            return Ok(Some((d, elem.ty())));
        }
        let Some((base, m, args)) = self.dyn_method_expr(e, sid)? else { return Ok(None) };
        let Some(arr) = self.dyn_arr(&base, sid)? else { return Ok(None) };
        let elem = arr.elem;
        if let Some(key) = Self::assoc_key(&arr) {
            return self.assoc_value(&arr, m, args, key, sid).map(Some);
        }
        match m {
            "size" => {
                let d = self.tmp(32);
                self.arr_op(&arr, HeapOp::Size, d, NONE, NONE);
                Ok(Some((d, Type::vec(32, true))))
            }
            "pop_back" | "pop_front" => {
                if !args.is_empty() {
                    return self.err(format!("{m}() takes no arguments"));
                }
                let d = self.tmp(elem.w);
                let op = if m == "pop_back" { HeapOp::PopBack } else { HeapOp::PopFront };
                self.arr_op(&arr, op, d, NONE, NONE);
                self.dyn_done(&arr)?;
                Ok(Some((d, elem.ty())))
            }
            _ => self.err(format!("'{m}' gives no value")),
        }
    }

    /// A method of associative array `a` that gives a value: (slot, type).
    fn assoc_value(&mut self, a: &DynArr, m: &str, args: &[Expr], key: KeyKind, sid: usize) -> R<(u32, Type)> {
        let (slot, elem) = (a.slot, a.elem);
        let d = self.tmp(32);
        match m {
            "num" | "size" => self.assoc_op(AssocOp::Num, d, slot, NONE, NONE, elem, key),
            "exists" => {
                let [k] = args else { return self.err("exists() takes 1 argument") };
                let k = self.key_value(k, key, sid)?;
                self.assoc_op(AssocOp::Exists, d, slot, k, NONE, elem, key);
            }
            m if KEY_STEPS.contains(&m) => {
                // the key variable (a `ref` argument) gets the key found
                let [kv] = args else { return self.err(format!("{m}() takes 1 argument")) };
                let cur = match m {
                    "next" | "prev" => self.key_value(kv, key, sid)?,
                    _ => NONE,
                };
                let kw = Self::key_width(key);
                let out = self.tmp(kw);
                if cur != NONE {
                    self.emit(Instr::Copy { d: out, s: cur, w: kw });
                }
                let op = match m {
                    "first" => AssocOp::First,
                    "last" => AssocOp::Last,
                    "next" => AssocOp::Next,
                    _ => AssocOp::Prev,
                };
                self.assoc_op(op, d, slot, cur, out, elem, key);
                // (unchanged when there is no such key)
                let found = self.tmp(1);
                self.emit(Instr::Red { op: rt::RedOp::Bool, d: found, s: d, w: 32 });
                let j = self.emit(Instr::Jz { c: found, w: 1, to: 0 });
                self.store_value(&stmt::Lhs::Expr(kv, sid), out, kw, rt::StoreMode::Blocking)?;
                let h = self.here();
                self.patch(j, h);
            }
            _ => return self.err(format!("'{m}' gives no value")),
        }
        Ok((d, Type::vec(32, true)))
    }

    /// An element value (`e` of the element type) for storing into an array of `elem`.
    fn elem_value(&mut self, e: &Expr, elem: Elem, layout: Option<&Packed>, sid: usize) -> R<u32> {
        // an array (into an array of arrays): its copy, unless it is a new one
        if let Some((k, inner)) = self.inner_arr(elem) {
            let (h, new) = self.dyn_rhs_k(e, inner, Self::kind_key(k), sid)?;
            return Ok(if new { h } else { self.dyn_copy(h, k, inner) });
        }
        self.value_for(e, sid, elem.w, elem.ty(), layout)
    }

    /// A queue or dynamic array value: the slot of its handle and whether the array is new
    /// (else it belongs to a variable and is copied where it is stored).
    pub(crate) fn dyn_rhs(&mut self, e: &Expr, elem: Elem, sid: usize) -> R<(u32, bool)> {
        self.dyn_rhs_k(e, elem, None, sid)
    }

    /// The key type of an array kind (None: not an associative array).
    pub(crate) fn kind_key(k: DynKind) -> Option<KeyKind> {
        match k {
            DynKind::Assoc(k) => Some(k),
            _ => None,
        }
    }

    /// `dyn_rhs` for a target that is an associative array (`assoc`: its key type) or not.
    pub(crate) fn dyn_rhs_k(&mut self, e: &Expr, elem: Elem, assoc: Option<KeyKind>, sid: usize) -> R<(u32, bool)> {
        // a fixed-size array: its elements in a new array
        if assoc.is_none() {
            if let Some(f) = self.fixed_arr(e, sid)? {
                if f.elem.w != elem.w || f.elem.leaf != elem.leaf {
                    return self.err("the arrays have different element types");
                }
                return Ok((self.fixed_to_queue(&f), true));
            }
        }
        if let Some(am) = self.arr_method(e, sid)? {
            if crate::arrmeth::LOCATE.contains(&am.m.as_str()) && assoc.is_none() {
                let Type::Dyn { elem: el, .. } = self.arr_method_type(&am, sid)? else { unreachable!() };
                if el.w != elem.w || el.leaf != elem.leaf {
                    return self.err("the arrays have different element types");
                }
                return Ok((self.arr_locate(&am, sid)?, true));
            }
        }
        if let Some(a) = self.dyn_arr(e, sid)? {
            let el = a.elem;
            if el != elem && (el.w != elem.w || el.leaf != elem.leaf) {
                return self.err("the arrays have different element types");
            }
            return Ok((a.slot, false));
        }
        match &e.kind {
            // `'{key: v, ..., default: v}` (IEEE 1800-2017 7.9.11): the entries, and the value
            // of keys without one
            // (a typed pattern, `T'{...}` of an array type, as an untyped one)
            ExprKind::Pattern(_, items) if let Some(key) = assoc => {
                let items = self.expand_pattern(items, sid)?;
                let d = self.tmp(64);
                let z = self.const_slot(&Const::zero(64));
                self.emit(Instr::Copy { d, s: z, w: 64 });
                for it in &items {
                    let (k, v) = match it {
                        PatItem::Index(k, v) => (Some(k.clone()), v),
                        PatItem::Key(n, v) => (Some(Expr::from(ExprKind::Ident(n.clone()))), v),
                        PatItem::Default(v) => (None, v),
                        _ => return self.err("an assignment pattern for an associative array needs keys (`'{key: value, default: value}`)"),
                    };
                    let v = self.elem_value(v, elem, None, sid)?;
                    match k {
                        Some(k) => {
                            let k = self.key_value(&k, key, sid)?;
                            self.assoc_op(AssocOp::Set, NONE, d, k, v, elem, key);
                        }
                        None => self.assoc_op(AssocOp::SetDefault, NONE, d, NONE, v, elem, key),
                    }
                }
                Ok((d, true))
            }
            ExprKind::NewArray(..) | ExprKind::Concat(_) | ExprKind::Pattern(..) | ExprKind::Range(..) if assoc.is_some() => {
                self.err("expected an associative array value")
            }
            ExprKind::NewArray(n, init) => {
                let size = self.expr(n, sid, 32, true)?;
                // `new[n](a)`: the initializer is an array (IEEE 1800-2017 7.5.1)
                let src = match init {
                    Some(i) => self.dyn_rhs(i, elem, sid)?.0,
                    None => NONE,
                };
                let d = self.tmp(64);
                self.heap_op(HeapOp::New, d, NONE, size, src, elem);
                Ok((d, true))
            }
            ExprKind::Concat(_) | ExprKind::Pattern(..) => {
                let expanded;
                let parts: Vec<&Expr> = match &e.kind {
                    ExprKind::Concat(v) => v.iter().collect(),
                    ExprKind::Pattern(_, items) => {
                        expanded = self.expand_pattern(items, sid)?;
                        let mut v = Vec::new();
                        for it in &expanded {
                            match it {
                                PatItem::Pos(x) => v.push(x),
                                _ => return self.err("a keyed assignment pattern for a queue or dynamic array is not supported"),
                            }
                        }
                        v
                    }
                    _ => unreachable!(),
                };
                // an empty array, then the parts appended
                let d = self.tmp(64);
                let z = self.const_slot(&Const::zero(64));
                self.emit(Instr::Copy { d, s: z, w: 64 });
                for p in parts {
                    if matches!(self.type_of(p, sid), Ok(Type::Dyn { .. })) {
                        let (h, _) = self.dyn_rhs(p, elem, sid)?;
                        self.heap_op(HeapOp::Append, NONE, d, NONE, h, elem);
                    } else {
                        let v = self.elem_value(p, elem, None, sid)?;
                        self.heap_op(HeapOp::PushBack, NONE, d, NONE, v, elem);
                    }
                }
                Ok((d, true))
            }
            // a streaming concatenation (IEEE 1800-2017 11.4.14): its bits as the elements
            ExprKind::Stream { left, slice, items } => {
                if elem.leaf != Leaf::Bits {
                    return self.err("a streaming concatenation assigned to a queue or dynamic array of reals or strings is not supported");
                }
                let st = self.stream_bits(*left, slice.as_deref(), items, sid)?;
                let d = self.tmp(64);
                self.heap_op(HeapOp::FromBits, d, st, NONE, NONE, elem);
                Ok((d, true))
            }
            ExprKind::Range(a, lo, hi) if self.dyn_arr_type(a, sid)?.is_some() => {
                let (lo, hi) = (self.dyn_index(a, lo, sid)?, self.dyn_index(a, hi, sid)?);
                let arr = self.dyn_arr(a, sid)?.unwrap();
                let d = self.tmp(64);
                self.heap_op(HeapOp::Slice, d, arr.slot, lo, hi, arr.elem);
                Ok((d, true))
            }
            ExprKind::Cond(c, x, y) => {
                // (both arrays are made; the condition picks one)
                let k = match assoc {
                    Some(key) => DynKind::Assoc(key),
                    None => DynKind::Queue(0),
                };
                let x = self.dyn_owned(x, k, elem, sid)?;
                let y = self.dyn_owned(y, k, elem, sid)?;
                let (cv, cw) = self.truth(c, sid)?;
                let b = self.tmp(1);
                self.emit(Instr::Red { op: rt::RedOp::Bool, d: b, s: cv, w: cw });
                let d = self.tmp(64);
                self.emit(Instr::Mux { d, c: b, cw: 1, t: x, f: y, w: 64 });
                Ok((d, true))
            }
            ExprKind::Call(name, args) if self.lookup_func(name, sid).is_some() || matches!(self.type_of(e, sid), Ok(Type::Dyn { .. })) => {
                // a function returning an array: its result variable
                match self.call(name, args, sid, false)? {
                    (Some(slot), _, _) => Ok((slot, false)),
                    _ => self.err(format!("'{name}' gives no value")),
                }
            }
            // a method returning an array
            ExprKind::MethodCall(..) | ExprKind::StaticCall(..) if matches!(self.type_of(e, sid), Ok(Type::Dyn { .. })) => match self.obj_value(e, sid)? {
                Some((slot, _)) => Ok((slot, false)),
                None => self.err("expected a queue or dynamic array value"),
            },
            _ => self.err("expected a queue or dynamic array value"),
        }
    }

    /// A queue or dynamic array value as a new array (a variable's array copied).
    pub(crate) fn dyn_owned(&mut self, e: &Expr, kind: DynKind, elem: Elem, sid: usize) -> R<u32> {
        // another array: equivalent element types (IEEE 1800-2017 6.22.2: same signedness,
        // both 2-state or both 4-state)
        if let Some((_, el)) = self.dyn_arr_type(e, sid)? {
            if el.leaf == Leaf::Bits && elem.leaf == Leaf::Bits && el.class == NONE && elem.class == NONE {
                if el.two_state != elem.two_state {
                    return self.err("arrays assigned to each other need equivalent element types (one is 2-state, the other 4-state)");
                }
                if el.signed != elem.signed {
                    return self.err("arrays assigned to each other need equivalent element types (their signedness differs)");
                }
            }
        }
        let (h, fresh) = self.dyn_rhs_k(e, elem, Self::kind_key(kind), sid)?;
        let h = if fresh {
            h
        } else {
            let d = self.tmp(64);
            self.heap_op(HeapOp::Copy, d, h, NONE, NONE, elem);
            d
        };
        // a bounded queue keeps its first elements
        if let DynKind::Queue(b) = kind {
            if b > 0 {
                self.heap_op_t(HeapOp::Truncate, NONE, h, NONE, NONE, elem, kind);
            }
        }
        Ok(h)
    }

    /// An assignment pattern with more elements than bounded queue `name` holds: the
    /// reference's compile-time warning and the pattern cut to the first elements.
    pub(crate) fn bounded_pattern(&mut self, rhs: &Expr, lhs: &Expr, sid: usize) -> Option<Expr> {
        let ExprKind::Pattern(None, items) = &rhs.kind else { return None };
        let (s, _) = self.dyn_var(lhs, sid)?;
        let Type::Dyn { kind: DynKind::Queue(b), .. } = self.sig_type(s) else { return None };
        if b == 0 || items.len() <= b as usize {
            return None;
        }
        let name = match &lhs.kind {
            ExprKind::Ident(n) => n.clone(),
            ExprKind::Hier(p) => p.last().cloned().unwrap_or_default(),
            _ => return None,
        };
        let w = format!(
            "{}: Warning: Array pattern assignment has more elements ({}) than bounded queue '{name}' supports ({b}).\n         Only using first {b} elements.", self.loc(),
            items.len()
        );
        self.diag.warnings.push(w);
        Some(ExprKind::Pattern(None, items[..b as usize].to_vec()).into())
    }

    /// Free the array of the queue variable assigned by `lhs` (before a blocking assignment
    /// of a new array to it).
    pub(crate) fn dyn_free_target(&mut self, lhs: &Expr, sid: usize) {
        if let Some((s, elem)) = self.dyn_var(lhs, sid) {
            let slot = self.sig(s).slot;
            self.heap_op(HeapOp::Free, NONE, slot, NONE, NONE, elem);
        }
    }

    /// `q[i] = v` of a queue or dynamic array: returns false if `lhs` is no such element.
    pub(crate) fn dyn_elem_assign(&mut self, lhs: &Expr, rhs: &Expr, sid: usize) -> R<bool> {
        let ExprKind::Index(a, _) = &lhs.kind else { return Ok(false) };
        let Some((_, elem)) = self.dyn_arr_type(a, sid)? else { return Ok(false) };
        // (a struct element of an array property: its layout, for an assignment pattern)
        let layout = self.prop_elem_layout(lhs, sid);
        let v = self.elem_value(rhs, elem, layout.as_ref(), sid)?;
        self.dyn_elem_store(lhs, v, sid)
    }

    /// Note the struct layout of the elements of queue or dynamic array `s` (declared with
    /// element layout `p`).
    pub(crate) fn dyn_layout(&mut self, s: u32, p: Option<&Packed>) {
        if let Some(p) = p.filter(|p| p.fields.is_some()) {
            self.sigs.elem_layout.insert(s, Rc::new(p.clone()));
        }
    }

    /// A store of the `w`-bit value in `slot` into a part of an element of a queue or
    /// dynamic array (`q[i][7:0]`, `q[i].f`): the element is read into a scratch variable,
    /// the part stored there and the element written back (at once, also for `<=`). False
    /// if `lhs` is no such target.
    pub(crate) fn dyn_part_store(&mut self, lhs: &Expr, slot: u32, w: u32, sid: usize) -> R<bool> {
        if !matches!(&lhs.kind, ExprKind::Member(..) | ExprKind::Index(..) | ExprKind::Range(..) | ExprKind::IndexedRange(..)) {
            return Ok(false);
        }
        let n = self.lv_norm(lhs, sid).unwrap_or_else(|| lhs.clone());
        let (ExprKind::Index(el, _) | ExprKind::Range(el, ..) | ExprKind::IndexedRange(el, ..)) = &n.kind else { return Ok(false) };
        let ExprKind::Index(a, i) = &el.kind else { return Ok(false) };
        let Some((kind, elem)) = self.dyn_arr_type(a, sid)? else { return Ok(false) };
        if elem.leaf != Leaf::Bits || elem.class != NONE {
            return Ok(false);
        }
        let ix = match kind {
            DynKind::Assoc(key) => self.key_value(i, key, sid)?,
            _ => self.dyn_index(a, i, sid)?,
        };
        let arr = self.dyn_arr(a, sid)?.unwrap();
        let tmp = self.elem_scratch(elem.w, sid);
        let ts = self.sig(tmp).slot;
        match Self::assoc_key(&arr) {
            Some(key) => self.assoc_op(AssocOp::Get, ts, arr.slot, ix, NONE, elem, key),
            None => self.arr_op(&arr, HeapOp::Get, ts, ix, NONE),
        }
        let name = self.sig(tmp).name.clone();
        let part: Expr = match n.kind {
            ExprKind::Index(_, b) => ExprKind::Index(Box::new(ExprKind::Ident(name).into()), b),
            ExprKind::Range(_, m, l) => ExprKind::Range(Box::new(ExprKind::Ident(name).into()), m, l),
            ExprKind::IndexedRange(_, b, pw, up) => ExprKind::IndexedRange(Box::new(ExprKind::Ident(name).into()), b, pw, up),
            _ => unreachable!(),
        }
        .into();
        self.store_value(&Lhs::Expr(&part, sid), slot, w, StoreMode::Blocking)?;
        match Self::assoc_key(&arr) {
            Some(key) => self.assoc_op(AssocOp::Set, NONE, arr.slot, ix, ts, elem, key),
            None => self.arr_op(&arr, HeapOp::Set, NONE, ix, ts),
        }
        self.dyn_done(&arr)?;
        Ok(true)
    }

    /// The scratch variable of `dyn_part_store` for `w`-bit elements, visible in scope `sid`.
    fn elem_scratch(&mut self, w: u32, sid: usize) -> u32 {
        let name = format!("$elem{w}");
        let s = match self.sigs.elem_scratch.get(&w) {
            Some(&s) => s,
            None => {
                let s = self.new_var(name.clone(), w, false);
                self.prog.names.pop();
                self.sigs.elem_scratch.insert(w, s);
                s
            }
        };
        self.scopes[sid].syms.insert(name, Sym::Sig(s));
        s
    }

    /// Store the element value in slot `v` to `q[i]` of a queue or dynamic array: returns
    /// false if `lhs` is no such element.
    pub(crate) fn dyn_elem_store(&mut self, lhs: &Expr, v: u32, sid: usize) -> R<bool> {
        let ExprKind::Index(a, i) = &lhs.kind else { return Ok(false) };
        let Some((kind, elem)) = self.dyn_arr_type(a, sid)? else { return Ok(false) };
        let ix = match kind {
            DynKind::Assoc(key) => self.key_value(i, key, sid)?,
            _ => self.dyn_index(a, i, sid)?,
        };
        let arr = self.dyn_arr(a, sid)?.unwrap();
        // an array into an array of arrays: a copy of it (arrays are values)
        let v = match self.inner_arr(elem) {
            Some((k, inner)) => self.dyn_copy(v, k, inner),
            None => v,
        };
        match Self::assoc_key(&arr) {
            Some(key) => self.assoc_op(AssocOp::Set, NONE, arr.slot, ix, v, elem, key),
            None => self.arr_op(&arr, HeapOp::Set, NONE, ix, v),
        }
        self.dyn_done(&arr)?;
        Ok(true)
    }

    /// `q.method(args);` of a queue or dynamic array: returns false if `name` is no such
    /// method.
    pub(crate) fn dyn_task(&mut self, name: &str, args: &[Expr], sid: usize) -> R<bool> {
        if let Some((b, m)) = name.rsplit_once('.') {
            let parts: Vec<String> = b.split('.').map(String::from).collect();
            let base: Expr = if parts.len() == 1 { ExprKind::Ident(parts[0].clone()) } else { ExprKind::Hier(parts) }.into();
            if self.fixed_order(&base, m, args, sid)? {
                return Ok(true);
            }
        }
        let Some((base, _, _, m)) = self.dyn_method(name, sid) else { return Ok(false) };
        let m = &name[name.len() - m.len()..];
        self.dyn_method_stmt(&base, m, args, sid)
    }

    /// `q.method(args);` as a method call (`obj.q`: an array property, `q`: an array of
    /// class handles): false if `obj` is no array.
    pub(crate) fn dyn_method_task(&mut self, obj: &Expr, m: &str, args: &[Expr], sid: usize) -> R<bool> {
        if self.fixed_order(obj, m, args, sid)? {
            return Ok(true);
        }
        if !METHODS.contains(&m) || self.dyn_arr_type(obj, sid)?.is_none() {
            return Ok(false);
        }
        self.dyn_method_stmt(obj, m, args, sid)
    }

    /// Method `m` of array `base` called as a statement.
    fn dyn_method_stmt(&mut self, base: &Expr, m: &str, args: &[Expr], sid: usize) -> R<bool> {
        let Some((kind, elem)) = self.dyn_arr_type(base, sid)? else { return Ok(false) };
        if let DynKind::Assoc(key) = kind {
            if m == "delete" {
                let k = match args {
                    [] => NONE,
                    [k] => self.key_value(k, key, sid)?,
                    _ => return self.err("delete() takes at most 1 argument"),
                };
                let arr = self.dyn_arr(base, sid)?.unwrap();
                self.assoc_op(AssocOp::Delete, NONE, arr.slot, k, NONE, elem, key);
                self.dyn_done(&arr)?;
            } else {
                // a value method called as a statement (`aa.first(k);`)
                let arr = self.dyn_arr(base, sid)?.unwrap();
                self.assoc_value(&arr, m, args, key, sid)?;
            }
            return Ok(true);
        }
        if crate::arrmeth::ORDER.contains(&m) {
            let arr = self.dyn_arr(base, sid)?.unwrap();
            self.arr_order(&arr, m, args)?;
            self.dyn_done(&arr)?;
            return Ok(true);
        }
        let nargs = |c: &Self, n: usize| -> R<()> {
            if args.len() != n {
                return c.err(format!("{m}() takes {n} argument{}", if n == 1 { "" } else { "s" }));
            }
            Ok(())
        };
        let (op, b, c) = match m {
            "push_back" | "push_front" => {
                nargs(self, 1)?;
                let v = self.elem_value(&args[0], elem, None, sid)?;
                (if m == "push_back" { HeapOp::PushBack } else { HeapOp::PushFront }, NONE, v)
            }
            "insert" => {
                nargs(self, 2)?;
                let ix = self.dyn_index(base, &args[0], sid)?;
                let v = self.elem_value(&args[1], elem, None, sid)?;
                (HeapOp::Insert, ix, v)
            }
            "delete" => {
                let ix = match args {
                    [] => NONE,
                    [i] => self.dyn_index(base, i, sid)?,
                    _ => return self.err("delete() takes at most 1 argument"),
                };
                (HeapOp::Delete, ix, NONE)
            }
            // a value method called for its effect (pop) or ignored (size)
            _ => {
                self.dyn_value(&Expr::from(ExprKind::MethodCall(Box::new(base.clone()), m.to_string(), args.to_vec())), sid)?;
                return Ok(true);
            }
        };
        let arr = self.dyn_arr(base, sid)?.unwrap();
        self.arr_op(&arr, op, NONE, b, c);
        self.dyn_done(&arr)?;
        Ok(true)
    }

    /// `a == b` / `a != b` of queues or dynamic arrays (1 bit).
    pub(crate) fn dyn_compare(&mut self, ne: bool, a: &Expr, b: &Expr, elem: Elem, sid: usize) -> R<u32> {
        let assoc = |c: &mut Self, e: &Expr| -> R<bool> { Ok(matches!(c.dyn_arr_type(e, sid)?, Some((DynKind::Assoc(_), _)))) };
        if assoc(self, a)? || assoc(self, b)? {
            return self.err("associative arrays cannot be compared");
        }
        let (x, _) = self.dyn_rhs(a, elem, sid)?;
        let (y, _) = self.dyn_rhs(b, elem, sid)?;
        let d = self.tmp(1);
        self.heap_op(HeapOp::Eq, d, x, y, NONE, elem);
        if ne {
            let n = self.tmp(1);
            self.emit(Instr::Un { op: rt::UnOp::Not, d: n, s: d, w: 1 });
            return Ok(n);
        }
        Ok(d)
    }

    /// An element value of type `t` in slot `v` where a `w`-bit vector is needed.
    pub(crate) fn dyn_to_vec(&mut self, v: u32, t: Type, w: u32, s: bool) -> R<u32> {
        Ok(match t {
            Type::Vec { w: ew, signed } => self.resize(v, ew, w, s && signed),
            Type::Real => {
                let d = self.tmp(w);
                self.emit(Instr::RToI { d, s: v, w, trunc: false });
                d
            }
            Type::Str => self.str_op(StrOp::ToVec, v, NONE, NONE, w),
            Type::Dyn { .. } => return self.err("a queue or dynamic array is not a vector"),
            Type::Class(_) | Type::Event => self.resize(v, 64, w, false),
        })
    }
}

/// Streaming concatenations with queues and dynamic arrays (IEEE 1800-2017 11.4.14): the
/// stream is made at run time as an array of 1-bit elements (`HeapOp::ToBits` & co.).
impl<'a> Compiler<'a> {
    /// The element of a bit stream.
    fn bit_elem() -> Elem {
        Self::elem_of(NetKind::Reg, 1, false)
    }

    /// The element type of a streaming concatenation item that is a queue or dynamic array
    /// (or `a with [r]`, a slice of one); None for another item.
    fn stream_dyn_item(&mut self, x: &Expr, sid: usize) -> R<Option<Elem>> {
        let base = match &x.kind {
            ExprKind::Range(a, ..) if self.dyn_arr_type(a, sid)?.is_some() => a,
            _ => x,
        };
        match self.dyn_arr_type(base, sid)? {
            None => Ok(None),
            Some((DynKind::Assoc(_), _)) => self.err("an associative array in a streaming concatenation"),
            Some((_, el)) if el.leaf != Leaf::Bits || el.class != NONE => self.err("a queue or dynamic array of reals, strings or class handles in a streaming concatenation is not supported"),
            Some((_, el)) => Ok(Some(el)),
        }
    }

    /// The bit stream of the items, reordered for `<<`: the slot of its handle.
    fn stream_bits(&mut self, left: bool, slice: Option<&Expr>, items: &[Expr], sid: usize) -> R<u32> {
        let bit = Self::bit_elem();
        let st = self.tmp(64);
        let z = self.const_slot(&Const::zero(64));
        self.emit(Instr::Copy { d: st, s: z, w: 64 });
        for x in items {
            if let Some(el) = self.stream_dyn_item(x, sid)? {
                let (h, _) = self.dyn_rhs(x, el, sid)?;
                let t = self.tmp(64);
                self.heap_op(HeapOp::ToBits { from: el.w }, t, h, NONE, NONE, bit);
                self.heap_op(HeapOp::Append, NONE, st, NONE, t, bit);
            } else {
                if !matches!(self.type_of(x, sid)?, Type::Vec { .. }) {
                    return self.err("a streaming concatenation of this type (only integral items, queues and dynamic arrays) is not supported");
                }
                let (v, w, _) = self.self_expr(x, sid)?;
                self.heap_op(HeapOp::PushBits { vw: w }, NONE, st, NONE, v, bit);
            }
        }
        if left {
            let k = self.stream_slice(slice, sid)? as u32;
            self.heap_op(HeapOp::Blocks { k, from_left: false }, NONE, st, NONE, NONE, bit);
        }
        Ok(st)
    }

    /// A run-time error message (not fatal) when the 32-bit value in `bad` is nonzero.
    fn stream_error(&mut self, bad: u32, msg: &str, sid: usize) -> R<()> {
        let skip = self.emit(Instr::Jz { c: bad, w: 32, to: 0 });
        let scope = self.scopes[sid].name.clone();
        let msg = format!("ERROR: {}: {msg}\n       Time: %0d  Scope: %m", self.loc().replace('%', "%%"));
        let a = [Some(ExprKind::Str(msg).into()), Some(ExprKind::SysCall("$__ticks".into(), Vec::new()).into())];
        let args = self.fmt_args(&a, sid)?;
        let texp = self.texp(sid);
        self.emit(Instr::Sys(Box::new(rt::SysTask::Display { nl: true, args, scope, fd: None, texp, radix: 'd' })));
        let h = self.here();
        self.patch(skip, h);
        Ok(())
    }

    /// The 32-bit value `a op b` of two slots.
    fn int_op(&mut self, op: rt::BinOp, a: u32, b: u32) -> u32 {
        let d = self.tmp(32);
        self.emit(Instr::Bin { op, d, a, b, w: 32 });
        d
    }

    /// A streaming concatenation with a queue or dynamic array as a `w`-bit value (11.4.14.2:
    /// left-justified, an error when the stream is wider); None if it has none.
    pub(crate) fn stream_dyn(&mut self, left: bool, slice: Option<&Expr>, items: &[Expr], sid: usize, w: u32) -> R<Option<u32>> {
        let mut any = false;
        for x in items {
            any |= self.stream_dyn_item(x, sid)?.is_some();
        }
        if !any {
            return Ok(None);
        }
        let bit = Self::bit_elem();
        let st = self.stream_bits(left, slice, items, sid)?;
        let d = self.tmp(w);
        self.heap_op(HeapOp::TakeBits { vw: w }, d, st, NONE, NONE, bit);
        let rest = self.tmp(32);
        self.heap_op(HeapOp::Size, rest, st, NONE, NONE, bit);
        self.stream_error(rest, &format!("a streaming concatenation is wider than its {w}-bit target"), sid)?;
        Ok(Some(d))
    }

    /// `{>> {items}} = rhs` (11.4.14.3) with a queue or dynamic array among the items or as
    /// `rhs`: the items take the stream's bits left to right; the first queue or dynamic array
    /// takes all the bits the fixed-size items after it leave (whole elements), any other one
    /// none, `a with [r]` the elements r names (a grows to hold them). False if there is no
    /// queue or dynamic array.
    pub(crate) fn stream_unpack_dyn(&mut self, left: bool, slice: Option<&Expr>, items: &[Expr], rhs: &Expr, mode: rt::StoreMode, sid: usize) -> R<bool> {
        let mut kinds = Vec::new();
        for x in items {
            kinds.push(self.stream_dyn_item(x, sid)?);
        }
        let src = self.dyn_arr_type(rhs, sid)?;
        if src.is_none() && kinds.iter().all(|k| k.is_none()) {
            return Ok(false);
        }
        let bit = Self::bit_elem();
        let mut widths = Vec::new();
        for (x, k) in items.iter().zip(&kinds) {
            widths.push(match k {
                None => self.type_of(x, sid)?.width(),
                Some(_) => 0,
            });
        }
        let fixed: u32 = widths.iter().sum();
        // the source as a stream
        let mut st = self.tmp(64);
        match src {
            Some((DynKind::Assoc(_), _)) => return self.err("an associative array as the source of a streaming concatenation"),
            Some((_, el)) => {
                if el.leaf != Leaf::Bits {
                    return self.err("a queue or dynamic array of reals or strings as the source of a streaming concatenation is not supported");
                }
                let (h, _) = self.dyn_rhs(rhs, el, sid)?;
                self.heap_op(HeapOp::ToBits { from: el.w }, st, h, NONE, NONE, bit);
            }
            None => {
                let z = self.const_slot(&Const::zero(64));
                self.emit(Instr::Copy { d: st, s: z, w: 64 });
                let (v, rw, _) = self.self_expr(rhs, sid)?;
                self.heap_op(HeapOp::PushBits { vw: rw }, NONE, st, NONE, v, bit);
            }
        }
        // too few bits for the fixed-size items: an error
        let size = self.tmp(32);
        self.heap_op(HeapOp::Size, size, st, NONE, NONE, bit);
        let need = self.const_slot(&Const::from_i64(fixed as i64, 32, false));
        let short = self.tmp(1);
        self.emit(Instr::Cmp { op: rt::CmpOp::Lt, d: short, a: size, b: need, w: 32 });
        let short32 = self.tmp(32);
        self.emit(Instr::Resize { d: short32, s: short, sw: 1, dw: 32, sign: false });
        self.stream_error(short32, &format!("a streaming concatenation of {fixed} bits or more is assigned fewer bits"), sid)?;
        // without a queue or dynamic array among the items: the stream's first bits
        if kinds.iter().all(|k| k.is_none()) {
            let t = self.tmp(64);
            self.heap_op(HeapOp::TakeElems, t, st, NONE, need, bit);
            st = t;
        }
        if left {
            let k = self.stream_slice(slice, sid)? as u32;
            self.heap_op(HeapOp::Blocks { k, from_left: true }, NONE, st, NONE, NONE, bit);
        }
        let mut greedy = true;
        for (i, (x, k)) in items.iter().zip(&kinds).enumerate() {
            let Some(el) = *k else {
                let w = widths[i];
                let d = self.tmp(w);
                self.heap_op(HeapOp::TakeBits { vw: w }, d, st, NONE, NONE, bit);
                self.store_value(&crate::stmt::Lhs::Expr(x, sid), d, w, mode)?;
                continue;
            };
            let arr = self.tmp(64);
            if let ExprKind::Range(a, lo, hi) = &x.kind {
                // `a with [lo:hi]`: hi - lo + 1 elements, placed from lo
                let n: Expr = ExprKind::Binary(BinOp::Add, Box::new(ExprKind::Binary(BinOp::Sub, hi.clone(), lo.clone()).into()), Box::new(ExprKind::Num(ferrooxide_front::ast::dec(1)).into())).into();
                let n = self.expr(&n, sid, 32, true)?;
                self.heap_op(HeapOp::TakeElems, arr, st, NONE, n, el);
                let lo = self.expr(lo, sid, 32, true)?;
                let target = self.dyn_arr(a, sid)?.unwrap();
                self.arr_op(&target, HeapOp::Place, NONE, lo, arr);
                self.dyn_done(&target)?;
                continue;
            }
            let n = if greedy {
                if items[i + 1..].iter().zip(&kinds[i + 1..]).any(|(y, k)| k.is_some() && matches!(y.kind, ExprKind::Range(..))) {
                    return self.err("`with` after the first queue or dynamic array of a streaming concatenation target is not supported");
                }
                // the bits the fixed-size items after it leave, in whole elements
                let after: u32 = widths[i + 1..].iter().sum();
                let size = self.tmp(32);
                self.heap_op(HeapOp::Size, size, st, NONE, NONE, bit);
                let after = self.const_slot(&Const::from_i64(after as i64, 32, false));
                let left_bits = self.int_op(rt::BinOp::Sub, size, after);
                let ew = self.const_slot(&Const::from_i64(el.w as i64, 32, false));
                self.int_op(rt::BinOp::DivS, left_bits, ew)
            } else {
                self.const_slot(&Const::zero(32))
            };
            greedy = false;
            self.heap_op(HeapOp::TakeElems, arr, st, NONE, n, el);
            let lt = self.type_of(x, sid)?;
            if let Type::Dyn { kind: kind @ DynKind::Queue(b), .. } = lt {
                if b > 0 {
                    self.heap_op_t(HeapOp::Truncate, NONE, arr, NONE, NONE, el, kind);
                }
            }
            if mode == rt::StoreMode::Blocking {
                self.dyn_free_target(x, sid);
            }
            self.store_value(&crate::stmt::Lhs::Expr(x, sid), arr, lt.width(), mode)?;
        }
        Ok(true)
    }
}
