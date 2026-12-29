//! Declarations: signals from their merged declarations, ports, initial values, implicit
//! nets, views of signals.

use crate::resolve::DeclTy;
use crate::types::Packed;
use crate::*;

/// A signal's declarations merged by name (`output [3:0] q; reg [3:0] q;`).
struct Merged<'d> {
    /// the port direction
    dir: Option<Dir>,
    /// the kind
    kind: NetKind,
    /// the net type
    net: NetType,
    /// a real-valued net
    real_net: bool,
    /// the drive strength
    strength: Option<(u8, u8)>,
    /// the net delay
    delay: Option<&'d Expr>,
    /// the declarations of the name, in order
    decls: Vec<&'d Decl>,
    /// from the types of `decls` (`merge_types`): kind, sign, the first packed range and
    /// further packed dimensions
    signed: bool,
    /// (see `signed`)
    range: Option<(i64, i64)>,
    /// (see `signed`)
    packed: Vec<(i64, i64)>,
    /// the type of the last declaration
    ty: Option<DeclTy>,
    /// declared with a type parameter's type
    tparam: bool,
    /// the unpacked dimensions
    dims: &'d [Range],
    /// the initializer
    init: Option<&'d Expr>,
    /// a queue or dynamic array
    heap: Option<&'d HeapKind>,
    /// of queues, dynamic or associative arrays of this kind
    inner: &'d [HeapKind],
    /// where the first declaration is
    line: Loc,
    /// declared as a port without a range (`input a;`)
    scalar_port: bool,
    /// the line of a declaration without a direction that has a range
    vec_line: Option<Loc>,
    /// a `const` variable
    konst: bool,
    /// a net that takes one driver only
    single: bool,
    /// an interconnect net
    interconnect: bool,
}

/// The evaluated shape of a declared signal.
struct Shape {
    /// the declared msb
    msb: i64,
    /// the declared lsb
    lsb: i64,
    /// the width (of an element)
    width: u32,
    /// signed
    signed: bool,
    /// the number of elements of an array (0: no array), its lowest index, a descending range
    depth: u32,
    /// (see `depth`)
    arr_lo: i64,
    /// (see `depth`)
    desc: bool,
    /// packed dimensions (the vector is flat)
    pk: Option<Vec<(i64, i64)>>,
    /// the dimensions of a multi-dimensional array (stored flat)
    md: Option<Vec<UnpackedDim>>,
    /// the kind (for VCD)
    kind: SigKind,
    /// a `real`
    is_real: bool,
    /// an `event`
    is_event: bool,
    /// the layout of a struct or of several packed dimensions
    layout: Option<Packed>,
}

impl<'a> Compiler<'a> {
    /// 2. the declarations of a scope, merged by name: the directions of its ports
    pub(crate) fn declarations(
        &mut self,
        items: &'a [Item],
        sid: usize,
        module_level: bool,
        port_conns: &HashMap<String, Option<Expr>>,
        parent_scope: Option<usize>,
    ) -> R<HashMap<String, Dir>> {
        let (order, mut merged) = self.merged_decls(items, sid)?;
        let mut port_dirs: HashMap<String, Dir> = HashMap::new();
        // the module's port list (signals named in port expressions have a direction but are
        // not ports themselves)
        let port_list = if module_level { self.hier.scope_module.get(&sid).map(|m| &m.ports) } else { None };
        for name in order {
            let mut mg = merged.remove(&name).unwrap();
            self.line = mg.line;
            self.merge_types(&name, &mut mg, sid)?;
            if let (true, Some(l)) = (mg.scalar_port && mg.dir.is_some(), mg.vec_line) {
                if let Some((a, b)) = mg.range {
                    self.scalar_port(&name, l, a, b, false)?;
                }
            }
            if port_list.is_some_and(|p| !p.contains(&name)) {
                mg.dir = None;
            }
            if let Some(d) = mg.dir {
                port_dirs.insert(name.clone(), d);
            }
            let (konst, single, ic) = (mg.konst, mg.single, mg.interconnect);
            self.declare(name.clone(), mg, sid, module_level, port_conns, parent_scope)?;
            if let Some(&Sym::Sig(s)) = self.scopes[sid].syms.get(&name) {
                if konst {
                    self.sigs.konst.insert(s);
                }
                if single {
                    self.nets.single.insert(s);
                }
                if ic {
                    self.nets.interconnect.insert(s);
                }
            }
        }
        Ok(port_dirs)
    }

    /// The declarations of `items`, merged by name, in the order of their first declaration.
    fn merged_decls(&mut self, items: &'a [Item], sid: usize) -> R<(Vec<String>, HashMap<String, Merged<'a>>)> {
        self.check_redeclared(items.iter().filter_map(|it| if let Item::Decl(d) = it { Some(d) } else { None }), false, sid)?;
        let mut order: Vec<String> = Vec::new();
        let mut merged: HashMap<String, Merged> = HashMap::new();
        for it in items {
            if let Item::Decl(d) = it {
                if d.genvar {
                    continue;
                }
                // (a net of a user-defined nettype: one driver only; a real-valued net of a
                // real nettype)
                self.line = d.line;
                let nettype = self.nettype_of(&d.ty, sid)?;
                let real_net = d.real_net || (nettype && matches!(self.resolve_dt(&d.ty, sid)?.ty, crate::types::Type::Real));
                let single = d.single || nettype;
                // (`input a;`: a scalar port, without a type of its own)
                let plain = d.ty.packed.is_empty() && matches!(d.ty.kind, TypeKind::Implicit | TypeKind::Int(IntKw::Logic | IntKw::Reg));
                let scalar_port = d.dir.is_some() && plain;
                let vec_line = (d.dir.is_none() && d.range_written).then_some(d.line);
                for dl in &d.names {
                    match merged.get_mut(&dl.name) {
                        Some(mg) => {
                            mg.scalar_port |= scalar_port;
                            mg.vec_line = mg.vec_line.or(vec_line);
                            if d.dir.is_some() {
                                mg.dir = d.dir;
                            }
                            mg.decls.push(d);
                            if d.net != NetType::Wire {
                                mg.net = d.net;
                            }
                            mg.real_net |= real_net;
                            mg.single |= single;
                            mg.interconnect |= d.interconnect;
                            if d.strength.is_some() {
                                mg.strength = d.strength;
                            }
                            if d.delay.is_some() {
                                mg.delay = d.delay.as_ref();
                            }
                            if !dl.dims.is_empty() {
                                mg.dims = &dl.dims;
                            }
                            if dl.init.is_some() {
                                mg.init = dl.init.as_ref();
                            }
                            if dl.heap.is_some() {
                                mg.heap = dl.heap.as_ref();
                                mg.inner = &dl.inner;
                            }
                        }
                        None => {
                            order.push(dl.name.clone());
                            merged.insert(
                                dl.name.clone(),
                                Merged {
                                    dir: d.dir,
                                    kind: NetKind::Wire,
                                    net: d.net,
                                    real_net,
                                    strength: d.strength,
                                    delay: d.delay.as_ref(),
                                    decls: vec![d],
                                    signed: false,
                                    range: None,
                                    packed: vec![],
                                    ty: None,
                                    tparam: false,
                                    dims: &dl.dims,
                                    init: dl.init.as_ref(),
                                    heap: dl.heap.as_ref(),
                                    inner: &dl.inner,
                                    line: dl.line,
                                    scalar_port,
                                    vec_line,
                                    konst: d.konst,
                                    single,
                                    interconnect: d.interconnect,
                                },
                            );
                        }
                    }
                }
            }
        }
        Ok((order, merged))
    }

    /// Kind, sign, packed range and dimensions and type of a signal from the types of its
    /// declarations (`output [3:0] q; reg q;`), resolved in scope `sid` before the declared
    /// name is in it (`input [w-1:0] w` uses an outer `w`).
    fn merge_types(&mut self, name: &str, mg: &mut Merged<'a>, sid: usize) -> R<()> {
        for (i, &d) in mg.decls.clone().iter().enumerate() {
            let t = self.decl_ty(d, sid)?;
            // (the dimensions of an array or queue type)
            if let Some(dl) = d.names.iter().find(|dl| dl.name == name) {
                if let std::borrow::Cow::Owned(full) = self.full_declarator(&t, dl)? {
                    // (the declaration lives as long as the elaboration)
                    let full: &'a Declarator = Box::leak(Box::new(full));
                    if !full.dims.is_empty() {
                        mg.dims = &full.dims;
                    }
                    if full.heap.is_some() {
                        mg.heap = full.heap.as_ref();
                        mg.inner = &full.inner;
                    }
                    // (the member defaults of a struct type)
                    if mg.init.is_none() {
                        mg.init = full.init.as_ref();
                    }
                }
            }
            if i == 0 || (d.explicit_kind && t.kind != NetKind::Wire) {
                mg.kind = t.kind;
            }
            mg.signed |= t.signed;
            if t.range.is_some() {
                mg.range = t.range;
                mg.packed = t.packed.clone();
            }
            mg.tparam |= t.r.param;
            if t.r.param {
                // (an input port of a logic type is a net)
                mg.kind = if t.kind == NetKind::Reg && matches!(mg.dir, Some(Dir::Input | Dir::Inout)) { NetKind::Wire } else { t.kind };
                (mg.signed, mg.range, mg.packed) = (t.signed, t.range, t.packed.clone());
            }
            mg.ty = Some(t);
        }
        self.line = mg.line;
        Ok(())
    }

    /// The range, packed and unpacked dimensions and kind of a declared signal, evaluated.
    fn decl_shape(&mut self, name: &str, mg: &mut Merged, sid: usize) -> R<Shape> {
        let range_v = mg.range;
        let packed_v = mg.packed.clone();
        let (mut msb, mut lsb) = range_v.unwrap_or((0, 0));
        // packed dimensions: one flat vector [W-1:0], the dimensions kept for selects
        let mut pk: Option<Vec<(i64, i64)>> = None;
        if !packed_v.is_empty() {
            let mut dims = vec![(msb, lsb)];
            dims.extend(packed_v.iter().copied());
            let w: i64 = dims.iter().map(|(a, b)| (a - b).abs() + 1).product();
            (msb, lsb) = (w - 1, 0);
            pk = Some(dims);
        }
        let layout = mg.ty.as_ref().and_then(|t| t.layout());
        let mut signed = mg.signed;
        let kind = match mg.kind {
            NetKind::Wire => SigKind::Wire,
            NetKind::Integer => {
                (msb, lsb) = (31, 0);
                signed = true;
                SigKind::Integer
            }
            NetKind::Real if mg.real_net => {
                (msb, lsb) = (63, 0);
                SigKind::Wire
            }
            NetKind::Time | NetKind::Real => {
                (msb, lsb) = (63, 0);
                SigKind::Reg
            }
            NetKind::Event => SigKind::Reg,
            NetKind::String | NetKind::Class => {
                (msb, lsb) = (63, 0);
                SigKind::Reg
            }
            NetKind::Int(n) => {
                if range_v.is_none() {
                    (msb, lsb) = (n as i64 - 1, 0);
                }
                SigKind::Integer
            }
            _ => SigKind::Reg,
        };
        let is_real = mg.kind == NetKind::Real;
        let is_event = mg.kind == NetKind::Event;
        let width = ((msb - lsb).abs() + 1) as u32;
        // a multi-dimensional array is stored flat (row-major); `md` keeps its dimensions
        let mut md: Option<Vec<UnpackedDim>> = None;
        let mut desc = false;
        let (depth, arr_lo) = match mg.dims.len() {
            0 => (0, 0),
            1 => {
                let (a, b) = (self.const_int(&mg.dims[0].0, sid)?, self.const_int(&mg.dims[0].1, sid)?);
                desc = a > b;
                (((a - b).abs() + 1) as u32, a.min(b))
            }
            _ => {
                let mut dims = Vec::new();
                let mut total: u64 = 1;
                for (x, y) in mg.dims {
                    let (a, b) = (self.const_int(x, sid)?, self.const_int(y, sid)?);
                    let n = ((a - b).abs() + 1) as u32;
                    total *= n as u64;
                    dims.push((a.min(b), n, a > b));
                }
                if total > u32::MAX as u64 {
                    return self.err(format!("array '{name}' is too large"));
                }
                md = Some(dims);
                (total as u32, 0)
            }
        };
        Ok(Shape { msb, lsb, width, signed, depth, arr_lo, desc, pk, md, kind, is_real, is_event, layout })
    }

    /// Signal `name` of scope `sid` from its merged declarations.
    fn declare(
        &mut self,
        name: String,
        mut mg: Merged<'a>,
        sid: usize,
        module_level: bool,
        port_conns: &HashMap<String, Option<Expr>>,
        parent_scope: Option<usize>,
    ) -> R<()> {
        let sh = self.decl_shape(&name, &mut mg, sid)?;
        let full = format!("{}.{}", self.scopes[sid].name, name);
        // a port of a module instance
        if let (Some(dir), Some(ps), true) = (mg.dir, parent_scope, module_level) {
            if let Some(Some(conn)) = port_conns.get(&name) {
                if mg.heap.is_none() && mg.kind != NetKind::Class {
                    return self.declare_port(name, full, mg, sh, dir, conn, ps, sid);
                }
            }
        }
        let Shape { msb, lsb, width, signed, depth, arr_lo, desc, mut pk, mut md, kind, is_real, is_event, layout } = sh;
        // a queue or dynamic array: a handle
        if let Some(h) = mg.heap {
            if mg.dir.is_some() && module_level {
                return self.err(format!("port '{name}': a queue or dynamic array port is not supported"));
            }
            let class = mg.ty.as_ref().and_then(|t| t.r.packed.class.clone());
            let elem = self.elem_for(mg.kind, width, signed, class.as_deref(), sid)?;
            let elem = self.nest_elem(elem, mg.inner, sid)?;
            let s = self.new_dyn(full, &name, elem, h, sid)?;
            if let Some(t) = &mg.ty {
                self.dyn_enum(s, &t.r.packed, sid);
            }
            self.dyn_layout(s, layout.as_ref());
            if let Some(init) = mg.init {
                let line = self.line;
                self.push_init(Job::Init { lhs: ExprKind::Ident(name.clone()).into(), rhs: init.clone(), scope: sid, line });
            }
            return Ok(());
        }
        // (an array of class handles: an array of 64-bit words, below)
        let mut class_arr = None;
        if mg.kind == NetKind::Class {
            // a class handle: starts as null; an initializer is assigned at time 0
            if mg.dir.is_some() {
                return self.err(format!("'{name}': a class handle port is not supported"));
            }
            let c = match mg.ty.as_ref().and_then(|t| t.r.packed.class.clone()) {
                Some(n) => self.class_named(&n, sid)?,
                None => return self.err(format!("'{name}': a class handle without its class")),
            };
            if depth > 0 {
                if mg.init.is_some() {
                    return self.err(format!("'{name}': an initializer of an array of class handles is not supported"));
                }
                class_arr = Some(c);
            }
        }
        if mg.kind == NetKind::Class && class_arr.is_none() {
            let Some(types::Type::Class(c)) = mg.ty.as_ref().map(|t| t.r.ty) else { unreachable!() };
            let s = self.new_var(full, 64, false);
            self.sigs.types[s as usize] = types::Type::Class(c);
            self.zero_init(s);
            self.scopes[sid].syms.insert(name.clone(), Sym::Sig(s));
            if let Some(init) = mg.init {
                let line = self.line;
                self.push_init(Job::Init { lhs: ExprKind::Ident(name.clone()).into(), rhs: init.clone(), scope: sid, line });
            }
            return Ok(());
        }
        let s = self.new_signal(full, width, signed, depth, msb, lsb, arr_lo, kind);
        self.prog.signals[s as usize].vpi_type = sv_var_type(mg.kind, mg.ty.as_ref().map(|t| &t.r.packed));
        if width == 1 && mg.range.is_some() {
            self.prog.vpi_vectors.insert(s);
        }
        // (VPI: a packed array of structs or unions keeps its dimensions, the element's
        // bits last)
        if let Some(p) = mg.ty.as_ref().map(|t| &t.r.packed).filter(|p| p.fields.is_some() && !p.dims.is_empty()) {
            self.sigs.vpi_struct_dims.insert(s, crate::query::packed_dims(p));
        }
        if depth > 0 {
            // (its array methods and assignments with queues take the paths of those)
            self.sigs.has_dyn = true;
        }
        if desc {
            self.sigs.desc_arrays.insert(s);
        }
        if let Some(d) = pk.take() {
            self.sigs.packed_dims.insert(s, d);
            self.scopes[sid].syms.insert(format!("$flat:{name}"), Sym::Sig(s));
        }
        if let Some(d) = md.take() {
            self.sigs.md_dims.insert(s, d);
            // the flat storage, for index chains already turned into one index
            self.scopes[sid].syms.insert(format!("$flat:{name}"), Sym::Sig(s));
        }
        if is_real {
            self.mark_real(s);
            if mg.ty.as_ref().is_some_and(|t| t.r.packed.short_real) {
                self.sigs.short_reals.insert(s);
            }
        }
        if mg.kind == NetKind::String {
            self.mark_string(s);
        }
        if let Some(c) = class_arr {
            // every element starts as null
            self.sigs.types[s as usize] = types::Type::Class(c);
            self.zero_init(s);
        }
        if is_event {
            self.zero_init(s);
            self.prog.signals[s as usize].event = true;
            // the time of the last trigger, for `.triggered` (never at the start)
            let ht = self.new_var(format!("{}.{name}$trig", self.scopes[sid].name), 64, false);
            self.prog.names.pop();
            let slot = self.sig(ht).slot as usize;
            self.prog.mem[slot] = !0;
            self.prog.mem[slot + 1] = 0;
            self.scopes[sid].syms.insert(format!("{name}$trig"), Sym::Sig(ht));
            // toggled by `->>` in the NBA region; a process then triggers the event
            let nb = self.new_var(format!("{}.{name}$nba", self.scopes[sid].name), 1, false);
            self.prog.names.pop();
            self.zero_init(nb);
            self.scopes[sid].syms.insert(format!("{name}$nba"), Sym::Sig(nb));
            self.sigs.has_events = true;
        }
        self.mark_two_state(s, mg.kind);
        if mg.net != NetType::Wire {
            self.nets.net_types.insert(s, mg.net);
            if matches!(mg.net, NetType::Supply0 | NetType::Supply1) {
                let d = if mg.net == NetType::Supply1 { "1" } else { "0" };
                let rhs = ExprKind::Num(Number { size: None, signed: false, base: 2, based: true, digits: d.into(), fill: true });
                let line = self.line;
                self.nets.cur_strength = Some((7, 7));
                self.push_job(Job::Assign { lhs: ExprKind::Ident(name.clone()).into(), rhs: rhs.into(), delay: None, scope: sid, line });
                self.nets.cur_strength = None;
            }
        }
        self.scopes[sid].syms.insert(name.clone(), Sym::Sig(s));
        self.set_layout(s, &name, layout, sid)?;
        // `unconnected_drive: an unconnected input port is pulled
        if let (Some(Dir::Input), true, Some(up)) = (mg.dir, module_level, self.scopes[sid].uncdrive) {
            if parent_scope.is_some() && !matches!(port_conns.get(&name), Some(Some(_))) && depth == 0 {
                self.nets.pulls.entry(s).or_default().push((0, width, up));
            }
        }
        if let Some(init) = mg.init {
            self.decl_init(init, s, kind, mg.kind, is_real, depth, width, mg.strength, mg.delay, &name, sid)?;
        }
        Ok(())
    }

    /// Port `name` of a module instance, connected to `conn` in the parent scope `ps`: another
    /// name for the connected signal where it can be, else a signal of its own driven by
    /// (input) or driving (output) the connection.
    #[allow(clippy::too_many_arguments)]
    fn declare_port(&mut self, name: String, full: String, mg: Merged<'a>, sh: Shape, dir: Dir, conn: &Expr, ps: usize, sid: usize) -> R<()> {
        let Shape { msb, lsb, width, signed, depth, arr_lo, desc, mut pk, md, kind, is_real, is_event: _, layout } = sh;
        // an interconnect net takes the type of the ports it connects (IEEE 1800-2017 6.6.8);
        // here it is a net of its own width: the ports must be 4-state vectors of that width
        if let Some(s) = self.interconnect_of(conn, ps) {
            let si = self.sig(s);
            if is_real || depth > 0 || pk.is_some() || md.is_some() || si.width != width || !matches!(mg.kind, NetKind::Wire | NetKind::Reg | NetKind::Integer | NetKind::Time) {
                let n = si.name.rsplit('.').next().unwrap_or_default().to_string();
                return self.err(format!("interconnect net '{n}' connected to port '{name}' of another type or width is not supported"));
            }
        }
        let mut aliased = None;
        if depth == 0 {
            if let ExprKind::Ident(pn) = &conn.kind {
                let sym = match self.lookup(pn, ps) {
                    Some(s) => Some(s),
                    None => {
                        // implicit net in the parent
                        let s = self.implicit_net(pn, width, ps)?;
                        let _ = (msb, lsb);
                        Some(Sym::Sig(s))
                    }
                };
                if let Some(Sym::Sig(s)) = sym {
                    let si = self.sig(s);
                    if si.width == width && si.depth == 0 {
                        aliased = Some(s);
                    }
                }
            }
        }
        if depth == 0 && aliased.is_none() {
            aliased = self.elem_port_alias(conn, ps, width, &full);
        }
        // an unpacked array port: another name for a connected array of the
        // same shape (element type, index range and direction)
        // (a multi-dimensional one: of the same dimensions and equivalent element types (IEEE
        // 1800-2017 6.22.2); index chains of it are turned into indexes of its flat storage,
        // `$flat:name`; a view when the element types differ)
        let mut md_view = false;
        let mut by_elem: Option<Vec<Expr>> = None;
        // an array port connected to an assignment pattern: element by element (IEEE
        // 1800-2017 10.9, 23.3.3)
        let by_pattern = depth > 0 && matches!(conn.kind, ExprKind::Pattern(..));
        if by_pattern && dir != Dir::Input && !positional_pattern(conn) {
            let d = if dir == Dir::Output { "output" } else { "inout" };
            return self.err(format!("the assignment pattern connected to {d} port '{name}' is a target: only positional items are allowed"));
        }
        let md_alias = match (&md, &conn.kind) {
            (Some(d), ExprKind::Ident(_) | ExprKind::Hier(_)) if pk.is_none() && !is_real && !mg.tparam => match self.resolve_base(conn, ps)? {
                Some(crate::expr::Base::Sig(a)) => {
                    let ai = self.sig(a);
                    let shape = self.sigs.md_dims.get(&a) == Some(d) && (ai.depth, ai.width, ai.signed) == (depth, width, signed) && !ai.real && !ai.string;
                    let two = matches!(mg.kind, NetKind::Bit) || matches!(mg.kind, NetKind::Int(n) if n > 0);
                    let theirs = self.layout(a);
                    let (same, equiv) = match (layout.as_ref(), theirs.as_deref()) {
                        (Some(p), Some(q)) => (crate::types::same_packed(p, q), integral(p) && integral(q) && p.two_state == q.two_state),
                        (None, None) => (true, true),
                        (Some(p), None) | (None, Some(p)) => (false, integral(p) && p.two_state == two),
                    };
                    let equiv = equiv && two == self.sigs.two_state.contains(&self.canon(a));
                    md_view = !same || (ai.msb, ai.lsb) != (msb, lsb);
                    (shape && (same || equiv)).then_some(a)
                }
                _ => None,
            },
            _ => None,
        };
        if let Some(a) = md_alias {
            aliased = Some(a);
        } else if depth > 0 && !by_pattern {
            let typed = mg.ty.as_ref().is_some_and(|t| t.r.packed.fields.is_some()) || mg.tparam;
            let same = match self.whole_array(conn, ps)? {
                Some((a, _)) => {
                    let ai = self.sig(a);
                    // (elements of a struct type: the same layout)
                    let same_type = !typed || layout.as_ref().zip(self.layout(a)).is_some_and(|(p, q)| crate::types::same_packed(p, &q));
                    md.is_none()
                        && pk.is_none()
                        && same_type
                        && !is_real
                        && (ai.depth, ai.arr_lo, ai.width, ai.msb, ai.lsb, ai.signed) == (depth, arr_lo, width, msb, lsb, signed)
                        && self.sigs.desc_arrays.contains(&a) == desc
                }
                None => false,
            };
            if same {
                aliased = self.whole_array(conn, ps)?.map(|x| x.0);
            } else {
                // a subarray, or an array of another index range or element type: a signal of
                // its own, connected element by element (IEEE 1800-2017 7.6: left to right)
                let shape: Vec<u32> = md.as_ref().map_or(vec![depth], |d| d.iter().map(|x| x.1).collect());
                let two = matches!(mg.kind, NetKind::Bit) || matches!(mg.kind, NetKind::Int(n) if n > 0);
                let Some(x) = self.array_elems(conn, ps)? else {
                    return self.err(format!("connecting array port '{name}' to this expression is not supported"));
                };
                let a = x.sig.map(|s| self.canon(s));
                let equiv = a.is_some_and(|a| self.sig(a).signed == signed && self.sigs.two_state.contains(&a) == two);
                if x.shape != shape || x.width != width || !equiv {
                    return self.err(format!("array port '{name}' is connected to an array of another shape or element type"));
                }
                let plain = a.is_some_and(|a| !self.sig(a).real && !self.sig(a).string) && pk.is_none() && !is_real && layout.as_ref().is_none_or(integral);
                if !plain || dir == Dir::Inout {
                    return self.err(format!("connecting array port '{name}' to an array of another index range or a subarray is not supported for this port"));
                }
                by_elem = Some(x.elems);
            }
        }
        if let Some(s) = aliased {
            let si = self.sig(s);
            let typed = mg.ty.as_ref().is_some_and(|t| t.r.packed.fields.is_some()) || mg.tparam;
            // (an array port of a struct type has the connected array's layout)
            let view = (si.msb, si.lsb, si.signed) != (msb, lsb, signed) || pk.is_some() || (typed && depth == 0) || md_view;
            let s = if view {
                // own range / sign / packed dimensions: a view
                let v = self.new_view(s, full.clone(), msb, lsb, signed);
                self.prog.names.pop();
                if let Some(d) = pk.take() {
                    self.sigs.packed_dims.insert(v, d);
                    self.scopes[sid].syms.insert(format!("$flat:{name}"), Sym::Sig(v));
                }
                v
            } else {
                s
            };
            let s0 = self.canon(s);
            if kind != SigKind::Wire && self.sig(s0).kind == SigKind::Wire {
                // a variable output collapsed onto a net: starts as x, not z
                let (slot, w) = (self.sig(s0).slot as usize, self.sig(s0).width);
                let n = rt::nw(w);
                for i in 0..n {
                    self.prog.mem[slot + i] = self.prog.mem[slot + n + i];
                }
                self.prog.signals[s0 as usize].kind = SigKind::Reg;
                self.prog.signals[s as usize].kind = SigKind::Reg;
            }
            self.scopes[sid].syms.insert(name.clone(), Sym::Sig(s));
            if let (Some(d), true) = (&md, md_alias.is_some()) {
                self.sigs.md_dims.insert(s, d.clone());
                self.scopes[sid].syms.insert(format!("$flat:{name}"), Sym::Sig(s));
            }
            self.prog.names.push((full, s));
            // (a layout belongs to this name: only on a view of its own)
            if view || (typed && depth > 0) {
                self.set_layout(s, &name, layout, sid)?;
            } else if let Some(l) = &layout {
                // (an element of an array of the port's enum: the signal is of it too)
                let id = self.packed_enum(l, sid);
                if id != NONE {
                    self.enums.sigs.entry(s).or_insert(id);
                }
            }
            if let Some(init) = mg.init {
                self.decl_init(init, s, kind, mg.kind, is_real, depth, width, mg.strength, mg.delay, &name, sid)?;
            }
            return Ok(());
        }
        let s = self.new_signal(full, width, signed, depth, msb, lsb, arr_lo, kind);
        self.prog.signals[s as usize].vpi_type = sv_var_type(mg.kind, mg.ty.as_ref().map(|t| &t.r.packed));
        if width == 1 && mg.range.is_some() {
            self.prog.vpi_vectors.insert(s);
        }
        // (VPI: a packed array of structs or unions keeps its dimensions, the element's
        // bits last)
        if let Some(p) = mg.ty.as_ref().map(|t| &t.r.packed).filter(|p| p.fields.is_some() && !p.dims.is_empty()) {
            self.sigs.vpi_struct_dims.insert(s, crate::query::packed_dims(p));
        }
        if let Some(d) = pk.take() {
            self.sigs.packed_dims.insert(s, d);
            self.scopes[sid].syms.insert(format!("$flat:{name}"), Sym::Sig(s));
        }
        if desc {
            self.sigs.desc_arrays.insert(s);
        }
        if is_real {
            self.mark_real(s);
            if mg.ty.as_ref().is_some_and(|t| t.r.packed.short_real) {
                self.sigs.short_reals.insert(s);
            }
        }
        if mg.kind == NetKind::String {
            self.mark_string(s);
        }
        if by_pattern {
            self.mark_two_state(s, mg.kind);
        }
        self.scopes[sid].syms.insert(name.clone(), Sym::Sig(s));
        self.set_layout(s, &name, layout, sid)?;
        let line = self.line;
        if by_pattern {
            // (the port by a hidden name in the parent's scope, where the pattern's items are)
            let hidden = format!("$port{s}");
            self.scopes[ps].syms.insert(hidden.clone(), Sym::Sig(s));
            self.scopes[ps].syms.insert(format!("$flat:{hidden}"), Sym::Sig(s));
            if let Some(d) = md {
                self.sigs.md_dims.insert(s, d);
                self.scopes[sid].syms.insert(format!("$flat:{name}"), Sym::Sig(s));
            }
            let pairs = self.array_pairs(&ExprKind::Ident(hidden).into(), conn, ps)?;
            for (o, t) in pairs.expect("an array port is an array") {
                if dir == Dir::Inout {
                    if !self.link_exprs(&o, ps, &t, ps, None) {
                        return self.err(format!("an item of the assignment pattern connected to inout port '{name}' is not a net, a select of one or a concatenation of them"));
                    }
                    continue;
                }
                let (lhs, rhs) = if dir == Dir::Input { (o, t) } else { (t, o) };
                self.push_job(Job::Assign { lhs, rhs, delay: None, scope: ps, line });
            }
            if let Some(init) = mg.init {
                self.decl_init(init, s, kind, mg.kind, is_real, depth, width, mg.strength, mg.delay, &name, sid)?;
            }
            return Ok(());
        }
        if let Some(theirs) = by_elem {
            // (the port's elements, by a hidden name in the parent's scope)
            let hidden = format!("$port{s}");
            self.scopes[ps].syms.insert(hidden.clone(), Sym::Sig(s));
            let dims = match md {
                Some(d) => {
                    self.sigs.md_dims.insert(s, d.clone());
                    self.scopes[sid].syms.insert(format!("$flat:{name}"), Sym::Sig(s));
                    self.scopes[ps].syms.insert(format!("$flat:{hidden}"), Sym::Sig(s));
                    d
                }
                None => vec![(arr_lo, depth, desc)],
            };
            let mut ours = vec![Expr::from(ExprKind::Ident(hidden))];
            for &d in &dims {
                ours = ours.into_iter().flat_map(|x| crate::codegen::dim_indexes(d).map(move |v| crate::codegen::index_expr(&x, v))).collect();
            }
            for (o, t) in ours.into_iter().zip(theirs) {
                let (lhs, rhs) = if dir == Dir::Input { (o, t) } else { (t, o) };
                self.push_job(Job::Assign { lhs, rhs, delay: None, scope: ps, line });
            }
            if let Some(init) = mg.init {
                self.decl_init(init, s, kind, mg.kind, is_real, depth, width, mg.strength, mg.delay, &name, sid)?;
            }
            return Ok(());
        }
        match dir {
            Dir::Input => {
                self.code.jobs.push(Job::PortIn { child_sig: s, expr: conn.clone(), scope: ps, line })
            }
            Dir::Output => {
                self.code.jobs.push(Job::PortOut { lhs: conn.clone(), child_sig: s, scope: ps, line })
            }
            Dir::Inout if self.link_exprs(&Expr::from(ExprKind::Ident(name.clone())), sid, conn, ps, None) => {}
            // (IEEE 1800-2017 23.3.3: an inout port connects to a net expression)
            Dir::Inout if !net_lvalue(conn) => return self.err(format!("inout port '{name}' must be connected to a net, a select of one or a concatenation of them")),
            Dir::Inout => return self.err(format!("connecting inout port '{name}' to this expression is not supported")),
        }
        if let Some(init) = mg.init {
            self.decl_init(init, s, kind, mg.kind, is_real, depth, width, mg.strength, mg.delay, &name, sid)?;
        }
        Ok(())
    }

    /// A new name for signal `base` with its own declared range and sign.
    pub(crate) fn new_view(&mut self, base: u32, name: String, msb: i64, lsb: i64, signed: bool) -> u32 {
        let base = self.canon(base);
        let mut info = self.sig(base).clone();
        info.name = name.clone();
        info.msb = msb;
        info.lsb = lsb;
        info.signed = signed;
        let ty = match self.sig_type(base) {
            types::Type::Vec { w, .. } => types::Type::vec(w, signed),
            t => t,
        };
        let id = self.push_signal(info, ty);
        self.prog.names.push((name, id));
        self.nets.view_of.insert(id, base);
        id
    }

    /// After code generation: instructions, event controls and names refer to the signals the
    /// views stand for.
    pub(crate) fn resolve_views(&mut self) {
        if self.nets.view_of.is_empty() {
            return;
        }
        let canon: Vec<u32> = (0..self.prog.signals.len() as u32).map(|s| self.canon(s)).collect();
        for p in &mut self.prog.procs {
            for ins in &mut p.code {
                rt::instr_sigs_mut(ins, &mut |s| *s = canon[*s as usize]);
            }
        }
        for c in &mut self.prog.ctls {
            for t in &mut c.triggers {
                t.0 = canon[t.0 as usize];
            }
        }
        for n in &mut self.prog.names {
            n.1 = canon[n.1 as usize];
        }
        for &v in self.nets.view_of.keys() {
            if self.prog.signals[v as usize].forced {
                self.prog.signals[canon[v as usize] as usize].forced = true;
            }
        }
    }

    /// The initializer of a declaration: a continuous assignment for a net, the start value
    /// for a variable.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn decl_init(
        &mut self,
        init: &Expr,
        s: u32,
        kind: SigKind,
        nkind: NetKind,
        is_real: bool,
        depth: u32,
        width: u32,
        strength: Option<(u8, u8)>,
        delay: Option<&Expr>,
        name: &str,
        sid: usize,
    ) -> R<()> {
        if let (0, Some(&id)) = (depth, self.enums.sigs.get(&s)) {
            self.check_enum(id, init, sid)?;
        }
        if kind == SigKind::Wire {
            self.nets.cur_strength = strength;
            self.push_job(Job::Assign {
                lhs: ExprKind::Ident(name.to_string()).into(),
                rhs: init.clone(),
                delay: delay.cloned(),
                scope: sid,
                line: self.line,
            });
            self.nets.cur_strength = None;
            return Ok(());
        }
        // a sparse array with one constant value for every element: the value its memory's
        // element holds for all of them
        if self.sig(s).sparse {
            if let ExprKind::Pattern(_, items) = &init.kind {
                if let [PatItem::Default(v)] = items.as_slice() {
                    if !is_real && self.is_const(v, sid) {
                        let c = self.const_eval_in(v, width, sid)?;
                        let (slot, n) = (self.sig(s).slot as usize, rt::nw(width));
                        for i in 0..n {
                            self.prog.mem[slot + i] = c.a[i];
                            self.prog.mem[slot + n + i] = c.b[i];
                        }
                        return Ok(());
                    }
                }
            }
        }
        // an initializer that is not a constant expression (6.8: it need not be one) is
        // assigned at time 0, before the processes start
        if self.decl_init_const(init, s, nkind, is_real, depth, width, sid).is_err() {
            let line = self.line;
            self.push_init(Job::Init { lhs: ExprKind::Ident(name.to_string()).into(), rhs: init.clone(), scope: sid, line });
        }
        Ok(())
    }

    /// The initial value of variable `s` from a constant initializer, set in memory.
    #[allow(clippy::too_many_arguments)]
    fn decl_init_const(&mut self, init: &Expr, s: u32, nkind: NetKind, is_real: bool, depth: u32, width: u32, sid: usize) -> R<()> {
        if nkind == NetKind::String {
            // the initial text
            let text = match &init.kind {
                ExprKind::Str(t) => t.chars().map(|c| c as u32 as u8).filter(|&c| c != 0).collect(),
                _ => {
                    let c = self.const_eval(init, sid)?;
                    let mut v = Vec::new();
                    for k in (0..c.w.div_ceil(8)).rev() {
                        let ch = (c.a[(8 * k / 64) as usize] >> (8 * k % 64)) as u8;
                        if ch != 0 {
                            v.push(ch);
                        }
                    }
                    v
                }
            };
            let h = self.intern(&text);
            let slot = self.sig(s).slot as usize;
            self.prog.mem[slot] = h;
            self.prog.mem[slot + 1] = 0;
            self.code.init_touch.push(s);
        } else if is_real {
            let r = self.const_real(init, sid)?;
            let slot = self.sig(s).slot as usize;
            self.prog.mem[slot] = r.to_bits();
            self.prog.mem[slot + 1] = 0;
            self.code.init_touch.push(s);
        } else {
            // (an unpacked array concatenation: element by element, at time 0)
            if depth > 0 && matches!(init.kind, ExprKind::Concat(_)) {
                return self.err("an unpacked array concatenation is assigned at time 0");
            }
            if depth == 0 {
                self.code.init_touch.push(s);
            }
            // an assignment pattern for the variable's type
            let layout = if depth == 0 { self.layout(s) } else { None };
            let r = self.with_target(init, layout.as_deref(), sid)?;
            let init = r.as_ref().unwrap_or(init);
            let c = self.const_eval_in(init, width, sid)?;
            let slot = self.sig(s).slot as usize;
            let n = rt::nw(width);
            for i in 0..n {
                self.prog.mem[slot + i] = c.a[i];
                self.prog.mem[slot + n + i] = c.b[i];
            }
        }
        Ok(())
    }

    /// An implicitly declared net (`default_nettype; `none` makes it an error).
    pub(crate) fn implicit_net(&mut self, n: &str, width: u32, sid: usize) -> R<u32> {
        let nt = self.scopes[sid].nettype.clone();
        let net = match nt.as_deref() {
            None => NetType::Wire,
            Some("none") => return self.err(format!("undeclared identifier '{n}' (`default_nettype none)")),
            Some("wand" | "triand") => NetType::Wand,
            Some("wor" | "trior") => NetType::Wor,
            Some("tri0") => NetType::Tri0,
            Some("tri1") => NetType::Tri1,
            Some("supply0") => NetType::Supply0,
            Some("supply1") => NetType::Supply1,
            Some(_) => NetType::Wire,
        };
        let full = format!("{}.{}", self.scopes[sid].name, n);
        let s = self.new_signal(full, width, false, 0, width as i64 - 1, 0, 0, SigKind::Wire);
        self.scopes[sid].syms.insert(n.to_string(), Sym::Sig(s));
        if net != NetType::Wire {
            self.nets.net_types.insert(s, net);
        }
        Ok(s)
    }
}

impl<'a> Compiler<'a> {
    /// The interconnect net `e` names, if any.
    pub(crate) fn interconnect_of(&self, e: &Expr, sid: usize) -> Option<u32> {
        if self.nets.interconnect.is_empty() {
            return None;
        }
        let sym = match &e.kind {
            ExprKind::Ident(n) => self.lookup(n, sid),
            ExprKind::Hier(p) => self.lookup_hier(p, sid),
            _ => None,
        };
        match sym {
            Some(Sym::Sig(s)) if self.nets.interconnect.contains(&s) => Some(s),
            _ => None,
        }
    }
}

/// A net lvalue (IEEE 1800-2017 23.3.3): a name, a select of one or a concatenation of them.
fn net_lvalue(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Ident(_) | ExprKind::Hier(_) => true,
        ExprKind::Index(a, _) | ExprKind::Range(a, _, _) | ExprKind::IndexedRange(a, _, _, _) => net_lvalue(a),
        ExprKind::Concat(v) => !v.is_empty() && v.iter().all(net_lvalue),
        _ => false,
    }
}

/// Whether layout `p` is of an integral type (a vector, a packed struct or union, not an
/// enum), equivalent to any other of its width, signedness and states (IEEE 1800-2017
/// 6.22.2).
fn integral(p: &crate::types::Packed) -> bool {
    p.fields.as_ref().is_none_or(|f| f.packed) && p.leaf == crate::types::Leaf::Bits && p.class.is_none() && p.dyn_arr.is_none() && p.enum_names.is_none()
}

/// The VPI type of a variable of SystemVerilog type `k` (with layout `p`; IEEE 1800-2017
/// 37.17, `sv_vpi_user.h`; 0: the one its kind gives).
fn sv_var_type(k: NetKind, p: Option<&crate::types::Packed>) -> u16 {
    if k == NetKind::Wire {
        return 0;
    }
    match p {
        Some(p) if p.enum_names.is_some() && p.enum_dims == 0 => return 617,
        Some(p) if p.fields.as_ref().is_some_and(|f| f.union) => return 619,
        Some(p) if p.fields.is_some() => return 618,
        _ => {}
    }
    match k {
        NetKind::Int(8) => 614,
        NetKind::Int(16) => 611,
        NetKind::Int(32) => 612,
        NetKind::Int(64) => 610,
        NetKind::Bit => 620,
        NetKind::Time => 63,
        _ => 0,
    }
}

/// Assignment pattern `e` has only positional items, also in the patterns nested in it, as
/// the target of an assignment must (IEEE 1800-2017 10.9).
fn positional_pattern(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Pattern(_, items) => items.iter().all(|i| matches!(i, PatItem::Pos(v) if positional_pattern(v))),
        _ => true,
    }
}
