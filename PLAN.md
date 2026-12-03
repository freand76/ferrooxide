# ferrooxide — plan

## Goals
- IEEE 1364-2005 Verilog and a usable SystemVerilog (1800-2017) subset: RTL and testbenches.
- Full 4-state semantics and the IEEE stratified event scheduler.
- **≥10x Icarus (vvp) throughput** on typical RTL + testbench workloads. Icarus is the
  baseline for speed only.
- The standard is the reference for behaviour (since 2026-11-25; before, the output matched
  Icarus). Coverage is measured with chipsalliance *sv-tests* (`tests/svtests.py`), behaviour
  is checked by our own suite (`tests/suite`). Where ferrooxide still copies an Icarus
  deviation (`DEVIATIONS.md`) it changes to the standard when a test needs it.
- One command, no intermediate files: `ferrooxide tb.v dut.v` parses, elaborates, compiles
  (milliseconds) and simulates.

## Status (2026-11-28)
- sv-tests: 5027 of 5112 (98.3%); all of chapters 5, 6, 11 and 20 outside UVM. Baseline in
  `target/svtests-baseline.res`.
- Speed: 13x (cpuish) and 19x (mixed) fewer cycles than Icarus; the real-design benchmark
  10-13x.
- Debug front ends: interactive mode, MCP server, `--vcd`/`--trace`, CDSP server with value
  history.

## Architecture

```
 .v/.sv files
     │  ferrooxide-front    preprocessor → lexer → syntax/: IEEE 1800 parser (syntax tree, only
     │                      type names resolved) → lower/: desugaring, names and types as
     ▼                      written; "X is not supported" at its line
   AST  (types, scoped names, imports and exports as written)
     │  ferrooxide-compile  elaboration: params, hierarchy flattening, port collapsing; names,
     │                      types, classes and packages resolved in scopes; a `Type` per
     │                      signal and `type_of(expr)`, packed layouts, IEEE width/sign
     ▼                      rules, codegen to bytecode (subroutines inlined)
  Program  (flat memory image + per-process bytecode + static fan-out tables + classes)
     │  ferrooxide-rt       event scheduler + bytecode VM, lowering to fast ops, fusion,
     ▼                      Cranelift JIT; string table and object heap (generic path)
  simulation
```

Key design decisions:
1. *Flat memory*: every signal, temporary and constant lives in one `Vec<u64>`; a value is
   `n` value words + `n` unknown words (00=0, 10=1, 01=z, 11=x), bits above the width 0.
2. *2-state fast path*: ops on ≤64-bit values check the unknown words once, then do plain
   machine arithmetic.
3. *Static everything*: temporaries per process, static event-control ids, a precomputed
   signal→waiter fan-out table; waking a process is a compare and a push.
4. *Port collapsing*: ports connected to whole signals or constant-index elements alias them.
5. *Processes are coroutines with one `pc`*; process *instances* (a fork branch started again
   while it runs) get their own id, JIT table and swapped-in frame.
6. *Rank-ordered combinational settle*: each dirty combinational process runs once per settle
   in rank order (from digsim-native); loops fall back to events.
7. *Cranelift JIT per process shape*: identical processes of different instances share code.
8. *Handles for dynamic data*: strings, queues, dynamic/associative arrays and class objects
   are one 64-bit word (0 = empty / `null`); their operations are generic-path instructions.

Scheduling order where IEEE leaves it open (kept from the Icarus days): wakes FIFO between
active processes and the settle, waiters of one change newest first, fork branches last to
first, time-0 processes by scope, `always_comb` after all others at time 0 (9.2.2.2.2).

## Done
- Verilog-2005: modules/ports (ANSI, non-ANSI, port expressions), parameters, generate,
  hierarchical names, `defparam`, arrays of instances, all operators with IEEE width/sign
  rules, functions/tasks (inlined; recursion through saved frames), fork/join, events,
  `disable`, force/release, nets with several drivers, strengths, `tran`, UDPs, gate and
  net delays, specify paths, `timescale`, reals, file I/O, plusargs, VCD.
- SystemVerilog data: typedefs, enums, packed and unpacked structs/unions (also array
  members), casts, assignment patterns (positional, keys, `default:`, type keys,
  replication), packages (import/export), `$unit`, interfaces/modports, strings, queues,
  dynamic and associative arrays with their methods, streaming concatenations, `chandle`,
  2-state types, unpacked array parameters.
- Classes: properties, constructors, inheritance, virtual/pure/extern/static methods,
  parameterized classes, forward declarations, static members through type parameters,
  constraints and `randomize()`, `randc` (cycles of up to 64-bit variables), `randcase`, mailbox, semaphore, `std::process`
  (self/status/kill/await).
- Procedural: `always_*`, `final`, `unique`/`priority`, `inside`, `foreach` (also over
  members, strings and queues; resolved in the compiler), `ref` arguments (by copy, see
  Unsupported), `wait fork`, programs.
- Assertions: immediate, deferred and concurrent (`assert`/`assume`/`cover property`,
  sequence and property operators, named sequences/properties, default clocking,
  `disable iff`, `$past` & co.), elaboration system tasks.
- Performance: fast ops, JIT per shape, scratch temporaries, element-level sensitivity,
  fusion of combinational chains, edge groups, wide ops in the JIT.
- Debug front ends: interactive mode (`-i`), MCP server (`--mcp`), CDSP debug server
  (`--cdsp`) with value history, `--vcd`/`--trace`, `--lint`.
- Restructuring (R0-R6): a complete IEEE 1800 parser with a syntax tree and a separate
  lowering; the compiler split into elaboration, types and codegen; `Type`/`type_of` in the
  compiler; spans on expressions; one declared type per parameter (R4 slice 5); declarations
  and function returns keep only their type, kind, sign and ranges derived from it.
- For UVM (2026-11-26): class typedef scopes (`C::type_id::create()`), DPI exports, static
  properties of parameterized classes (per specialization, inherited), enum methods through
  type parameters, bases specialized with the class's parameters or declared later,
  queues/associative arrays of queues and arrays of several dynamic dimensions, typedefs in
  subroutines, method calls on static calls' results.
- Process: own test suite in three modes (no other simulator needed), parser snapshots,
  sv-tests runner with baseline, regenerated sv-tests (`make generate-tests`, Python
  requirements in a scratch venv).

## Next (in priority order)
UVM must run eventually (item 7): new work keeps it possible. In particular, class
features must work per specialization and for classes declared later, and the event/wait
machinery must not assume static targets only (A3).

1. **R4, the rest: the compiler resolves names and types; the lowering only desugars.**
   DONE 2026-12-03 (decided 2026-11-28; the slices below say what moved, and what stays
   in the lowering and why). Before it, the lowering (`lower/`, ~8300 lines) keeps type,
   variable, class and package tables and hands the compiler pre-resolved types
   (`lower::SvType`), `this.`-rewritten names, enum constants as `localparam`s, `C$x`
   statics, `C#1` specializations and `$unit` items copied into each module. The compiler
   already has scopes, lookup, `Type`/`Packed`; it takes over all of that. End state: the
   AST keeps the statement and expression IR, declarations carry the syntax tree's
   `t::DataType`, typedefs are items in compiler scopes, and the lowering does only
   name-free expansions (case-inside, unique/priority, `iff`, `++`, foreach, named
   sequences/properties, `let`, randsequence, `matches`), with no name tables. Errors keep
   their line (better: a `Loc` with file and column, so lines in includes are right).

   Rules for every slice: one commit (or a few) per slice; all of `tests/suite.sh`,
   `cargo test --release` and `tests/svtests.py` unchanged or better at its end; no
   behaviour change except bugs it fixes (each with a test); the UVM compile time
   (`--elab-only` of chapter-16/16.12--property-uvm.sv) not more than 10% slower. Where a
   slice moves a computation, run old and new side by side first behind an env var
   (`FX_R4CHECK=1`: compare, report differences, run suite and sv-tests with it), then
   switch, then delete the old code.

   Slices, in order:
   1. **Locations.** DONE 2026-11-28 (columns are recorded, messages still print
      `file:line`). AST `Expr`/`Stmt` get a `Loc` (file index, line, column) instead of a
      bare line; the lowering copies the syntax tree's `Loc` (add the column in the
      lexer/parser if missing); `Compiler::line`/`file` set from it. Fixes the error lines
      past the end of a file in UVM tests (includes map to their file). Needed first: the
      later slices move errors from the lowering into the compiler.
   2. **A type resolver in the compiler.** `types.rs`: `resolve_dt(&t::DataType, sid) ->
      (Type, Option<Packed>)` from the syntax tree type: built-ins, packed dims, signing,
      structs/unions (packed, unpacked, tagged, member defaults), enums, named types
      looked up in compiler scopes, `type(e)`, type parameters, class and virtual
      interface types, queue/dynamic/associative dims. Typedefs become `Item::Typedef {
      name, ty: t::DataType }` in the AST (module, package, `$unit`, class, block,
      subroutine), declared in the compiler scope like parameters (forward typedefs: a
      placeholder). `Packed` gets a 2-state flag. Behind `FX_R4CHECK` compare with the
      layout from the lowering's `SvType` for every declaration.
      DONE 2026-12-02. The types are not `t::DataType` (its expressions are the syntax
      tree's) but `ast::DataType`, a mirror with lowered expressions and names as written
      (after `despec`), carried as `Decl::dt` / `SvType::dt` (`ast::Written`, left out of
      `{:?}`: types serve as specialization keys); `Item::Typedef` and `typedefs` of
      classes, blocks and subroutines, kept per scope in `Scope::typedefs` (not `syms`
      yet); `compiler::resolve` (`resolve_dt`, `Packed::two_state`). `FX_R4CHECK=1`
      compares module, package, block, subroutine and class property declarations: no
      differences in the own suite and all of sv-tests (2.8M declarations, UVM included;
      `tests/r4check.py`). Static properties (`C$x`) are checked in their class's scope.
   3. **Declarations use it.** `Decl::ty` becomes the syntax tree type (plus the
      declarator dims); the compiler derives kind, sign, ranges, layout, heap kinds from
      `resolve_dt` (`decls.rs`, `stmt.rs` block decls, subroutine ports and returns,
      class properties). The lowering's `decl_head`/`declarators` keep only names and
      initializers. Fixes known bugs: 2-state members of unpacked structs (start at 0,
      no x), selects of vector properties whose range is not `[w-1:0]`.
      MOSTLY DONE 2026-12-02. `Decl::ty` is the `ast::DataType` as written (`Decl::is_net`,
      `genvar` flags); `Compiler::decl_ty` (`resolve.rs`) gives kind, sign, packed ranges
      and layout to module signals, block and subroutine variables, subroutine ports and
      class properties; declarators carry their own dimensions only, the compiler adds a
      typedef's (`full_declarator`), the declarator's outer (deviation 9 of DEVIATIONS.md
      removed). Declarations the compiler makes of a type it resolved already use
      `TypeKind::Resolved(SvType)` (goes with `SvType` in slice 4). A struct whose members
      are all 2-state is 2-state. Left: 2-state members of a struct with 4-state ones
      (per-member start values and masks), selects of vector properties whose range is
      not `[w-1:0]` (reads ignore the range, part writes are rejected: the selects need
      mapping through the declared range, e.g. a layout for such properties without the
      struct walker re-walking its own flat select), function results (`ret_ty`, with
      slice 4). `decl_head` still builds an `SvType` for the lowering's own tables (until
      slices 4 and 6).
   4. **Types in expressions.** Casts `T'(e)` (today `$__cast`), `$bits(T)`, `$typename`,
      typed patterns `T'{...}`, `ExprKind::Type`, parameter types (`parameter T x`), type
      parameter values, `new` of a typed class: all carry `t::DataType` and resolve in the
      compiler. Then delete `SvType`, the lowering's `types` table, `data_type*`,
      `typedef`, `qualify_type`/`qualify_expr`, `respec_type`, `decl_type`,
      `later_typedefs`, `early`. Wins sv-test typedef_test_25 (undefined names in an
      unused typedef are now reported).
      DONE 2026-12-02 (but for the deletions, left for slices 6 and 8). `T'(e)` is `ExprKind::Cast` (string, real and other
      conversions chosen in the compiler, `type_cast`), `$bits(T)`, typed patterns, type
      keys, stream slices and `$typename` take their type from `Compiler::expr_dt` (the
      type as written, resolved in the compiler; `FX_R4CHECK` found no differences in 73k
      expression types of sv-tests). The AST still carries `Rc<SvType>` there (its `dt`).
      Type parameter values (`Sym::Type`, `PVal::Type`) are the compiler's `Resolved`
      (`type_value`, with the struct/enum `origin`), also as specialization keys;
      `types_match` uses them. A specialization a type parameter's default names is
      declared on demand (`spec_on_demand`). Bridges until the rest moves: `sv_of` (an
      `SvType` of a `Resolved`, for `resolve_type` of the `SvType`s left). Value parameters carry their type
      as written (`ParamDecl::ty`, `Compiler::param_ty`): a parameter of a type
      parameter's type now takes that type. Function results too (`SubroutineDecl::ret`,
      `Compiler::ret_ty`), associative array keys (`HeapKind::Assoc`: the lowering keeps
      its own key type in `assoc_keys` for `foreach` until slice 6), and `C::T` naming a
      class (`ClassDecl::types` is gone). The AST's types (casts, `ExprKind::Type`,
      patterns, type keys, type parameter defaults) are `ast::DataType`; the compiler
      takes no `SvType` but through `TypeKind::Resolved`, which only the lowering's types
      of a variable or expression (`$typename(x)`) still use
      (`FX_R4CHECK` reports each that reaches the compiler: only `$typename` in the suite
      and sv-tests). `SvType` DONE 2026-12-03: the lowering resolves no type; it writes
      every type as written (`data_type`) and keeps of a type name only what its tables
      need (`TypeName`: class, type parameter, enum/struct/union for forward typedefs).
      The checks that need a resolved type (packed struct members, enum base types, keys,
      nets of class type, arrays of queue typedefs) are the compiler's; `TypeKind::
      Resolved`, `Written` and the compiler's bridges (`resolve_type`, `sv_of`) are gone.
      typedef_test_25 DONE 2026-12-03: the compiler resolves every typedef of a module,
      package or generate scope after its declarations (an unused one is checked too),
      and reports a typedef defined through itself.
   5. **Enums in the compiler.** The constants are declared by the compiler when the
      typedef or declaration with the enum type is elaborated (in that scope; `p::C`,
      inherited ones in classes); the lowering's generated `localparam`s and `pending`
      go. Enum methods (`first`, `next(n)`, `name`, `num`) compile from the `Type` of any
      expression: fixes `p.status().name()` (known bug).
      DONE 2026-12-02. `ast::EnumType::items` (the names expanded, the values as
      written); the compiler declares the constants (`declare_enum`: base type, previous
      plus 1, the 2-state and sized-value checks) where it walks the items of a module,
      package or generate block (`Item::enums`: typedefs, declarations, parameters, type
      parameter defaults, function results), and in order with the parameters of a class,
      subroutine or block (`LocalConst::Enum`). Enums declared in blocks and subroutines
      now work (their constants were lost before). The lowering only lists the constants'
      names for its own tables (classes, packages, wildcard imports). Enum methods are
      `ExprKind::MethodCall`, compiled from `enum_of` of any expression (elements of
      arrays and queues, members, results, `with` iterators, chains, counts known at run
      time; `.name()` is a string).
   6. **Array queries, member types, struct details.** `$size`/`$left`/... /`$dimensions`,
      `$bits(var)`, `member_chain_type`, `struct_defaults` from the compiler's types; the
      lowering's `vars`/`declare_var`/`var_dims`/`array_query`/`expr_type` go.
      DONE 2026-12-02 (but for `vars`, see the end). The array queries, `$bits` of
      values and `$typename(e)` are the compiler's (`query.rs`: `query_dims` from the signal's dimensions and layout, a
      struct member's layout, an object property's declaration; `typeof_resolved` for
      `type(e)` and `$typename`, with unpacked dimensions and the 2-state rule of 11.8.1;
      a variable or port declared after the parameter that asks is read from its
      declaration). Fixes `$size(c[1])` of a multi-dimensional array and queries of
      vector properties with their declared range. `foreach` is the compiler's for
      every array (packed dimensions, strings, the loop variable of a struct, enum or
      class key typed from `Sigs::assoc_keys`); the lowering no longer types `with`
      iterators or loop variables: the compiler takes `v.m` / `v.m()` of an enum
      variable as its method (`enum_call`) and `h.p` of a handle as a property. Pattern
      matching is the compiler's (`Stmt::IfMatches`/`CaseMatches`, `ExprKind::
      CondMatches` with `MatchPattern`s as written; `compile/matches.rs` makes the tests
      from `typeof_resolved` of the value, pattern variables `type()` of their part):
      now of any value (elements, members, properties), not only variables. Member
      defaults of structs (7.2.2) are the compiler's: `Fields::defaults`, the start
      value made in `full_declarator` (`init_of` for subroutine locals and class
      properties). `expr_type` is gone: `type(e)` of an expression is a type the lowering
      does not know (as a type parameter's), so `type(arr[1])`, `type(s.f)` now work.
      What is left of `vars` lists package variables (slice 9); it goes with them.
   7. **Class name resolution.** Inside a class, an unqualified name is looked up in the
      class scope chain (own members, then base classes, then the enclosing scopes), in
      the compiler (`lookup` gets a class step); `this_expr`/`this_stmt`, `ClassNames`,
      `open_base`, `in_class`, the `C$x` static variables (static properties become
      variables of the class scope), `class_statics`, `extern_bodies` matching and the
      `with_obj` binding of `randomize() with` (and the `bound` flag) go. A class in a
      class (a class scope inside a class scope) comes with it: sv-test
      class_member_test_10.
      Static properties DONE 2026-12-02: every class's are variables of its scope
      (`ClassDecl::static_props`, no `C$x` next to the class): `x` in a method finds it by
      scope lookup, `C::x` / `C.x` through the class's scope (`visible_class_scope`: the
      class the name means there, not the first of that name), `h.x` through any handle
      expression (`static_via_handle`, selects of it `static_root`).
      `this.` DONE 2026-12-02: the lowering leaves member names as written; the compiler
      makes them explicit when it declares a class (`this.rs`: `this.p`, `this.m(..)`,
      static calls, unless a local hides the name), from the members it knows, also those
      of a base given by a type parameter, and class scopes hide the enclosing scopes'
      names of members in `lookup` (`Scope::members`). The rewritten declaration is shared
      by specializations whose members have the same names (`Classes::explicit`).
      `randomize() with` DONE 2026-12-02: names in its arguments and constraints stay as
      written (`ExprKind::Randomize::only`: the identifier list; `local::x` keeps its
      prefix); the compiler binds those the object has to it (`this::bind_with`), for any
      object (also of a type parameter's class, with an identifier list), and a method
      marks its own members there as `local::this.n` until then. `with_obj`, `bound` and
      `open_base` are gone.
      `C::x` DONE 2026-12-02: every `X::y` whose X is not a package (a class, a typedef or
      type parameter naming one, `C::T`) is `ExprKind::ClassMember` / `StaticCall` as
      written; the compiler decides between static property, static method and constant
      (`class_member_ro`), checks 8.25.1 (a parameterized class's name needs parameter
      values outside it; inside, it is the own specialization: `own_class`), and names
      static properties used as variables (`C::q.size()`, `foreach (C::a[i])`) by their
      variables (`statics_stmt`).
      Class checks DONE 2026-12-03: name conflicts of interface classes (8.26.6), pure
      constraints left (18.5.2, `ClassDecl::pure_constraints`) and the kind of base and
      interface classes are the compiler's; a bare `randomize()` outside a class is
      `std::randomize()` there; `C::T` of a type parameter is the compiler's, with the
      8.25.1 check for type names (`check_class_prefix`). `in_class` is gone.
      `ClassNames` DONE 2026-12-03: `C::T` and `C #(..)::x` as a type or a constant are the
      compiler's (`names.rs`: `spec_member_value`, `class_type_member`, from the types the
      class and its bases declare; `$bits(C #(4)::T)` read as an expression now works); the
      lowering keeps only which names are classes. Kept in the lowering: `extern_bodies`,
      the out-of-class bodies `C::f` matched to their prototypes by the class name as
      written among the items of the same scope (a syntactic merge, not a lookup; moving it
      would make the compiler rebuild the class declarations it borrows).
      Dotted names DONE 2026-12-02: the compiler gives `a.b.c`, `a.b.f(..)` and `C::x`
      their meaning (`names.rs`: members of a variable or struct parameter from the
      longest prefix that is one, methods of handles and enum values, static properties;
      a variable declared after the parameter that asks: `later_members`) before a
      statement, continuous assignment, port connection, block variable initializer,
      assertion leaf or constant expression is compiled. The lowering no longer uses the
      types of variables for this (`is_class_var`, `nested_call` and the branches of
      `chain` are gone); `vars` is left only for the package tables (slice 9).
      Nested classes DONE 2026-12-02 (`ClassDecl::classes`, declared in the outer class's
      scope; sv-test class_member_test_10).
   8. **Specializations.** `C #(args)` is resolved where it is used, in the compiler
      (one class instance per distinct parameter values); `despec`, `new_spec`,
      `Item::ClassSpec`, `ClassDecl::specs` go.
      Types DONE 2026-12-02: `C #(args)` written as a type is `TypeKind::Spec` (the
      arguments as written) and the compiler specializes it where it resolves the type
      (`Compiler::specialize`); a typedef of one is specialized with its scope's
      specializations (`spec_typedefs`, for `T::f()` / `D::T::x`). Base classes too
      (`ClassDecl::base_params`, specialized in the class's scope), and interface classes
      (`ClassDecl::interfaces`).
      Expressions DONE 2026-12-02: `C #(..)::x`, `C #(..)::f()`, `C #(..)::new`,
      `C #(..)::T` (`TypeKind::SpecMember`) and `C #(..)::T::f()` carry the class as
      written (`ast::ClassRef`); the compiler specializes it in the scope of the use
      (`Compiler::class_ref`, once per name and scope), so the arguments may name a
      block's or function's typedefs and parameters. `Item::ClassSpec`,
      `ClassDecl::specs` and `spec_on_demand` are gone; a typedef of a specialization
      names its class in any scope (`T::x`, `find_class`). The lowering still lists the
      specializations each module, package and class names, as written with the typedefs
      of the blocks and subroutines around them (`Item::SpecUse`,
      `ClassDecl::spec_uses`): the compiler makes them before code is compiled, so that
      virtual calls see them; this goes when virtual calls dispatch through tables (A3
      (2)). `despec` DONE 2026-12-03: the lowering's `C#()` names are gone (a type
      `C #(..)` is a class to its tables directly).
   9. **Packages and `$unit`.** Packages are compiler scopes read from `Item::Package`
      (no `pkg_modules`), `$unit` is one scope that modules import (no copies of
      `unit_items` into each module); imports, exports and the 26.3 wildcard rule
      (`WildCheck`) are checked in the compiler; the lowering's `Package` table and
      `mod_pkgs`, `unit_*`, `type_scope`, `pkg_ctx` go. `let` and named
      sequences/properties declared in packages then work (lookup in the package scope).
      Started 2026-12-03: the lowering writes a type name it does not know as written (the
      compiler reports unknown types); `later_typedefs` is gone. `T::new` and base and
      interface classes the lowering does not know are the compiler's (a base class
      declared later, `typedef class B;`, now works).
      Imports by name DONE 2026-12-03: a module's or package's imports reach the compiler
      as written (`Module::imports`: `P`, or `P::x` for one name, from the package that
      declares it), as a block's do (`scope_imports`); `import p::a;` no longer makes p's
      other names visible, and `p::x` no longer imports p (the compiler finds it in p's
      scope; a package typedef's key type is the package's). `use_package` is gone.
      `P::x` DONE 2026-12-03: the lowering writes `P::x` as written (a call `P.f(..)`), of
      the package that declares x when P exports it; the compiler finds what it is in P's
      scope (`P::f` without parentheses is a call: `pkg_func_name`). `Package::vars` and
      `funcs` are gone; a method of a variable another package exports now works.
      Exports and the wildcard rule DONE 2026-12-03: imports and exports reach the compiler
      as written (`ast::Import`, `Module::imports` / `unit_imports` / `exports`); the
      compiler checks `import P::x` (`scope_imports`), makes each package's export table
      (`package_exports`, `Scope::exported`, which `P::x` and wildcard imports go through)
      and checks the 26.3 wildcard rule (`check_wild_uses`) from the names the lowering
      lists as written (`Module::refs` of a package, `Module::wild_uses` of a module). The
      lowering's `Package` keeps only the kinds of the package's types (forward
      typedefs); `P::C` naming no class is the compiler's error (a class another package
      exports now works as a base, `extends q::D`). `$unit` is one scope already (the file-scope items
      are not copied into modules).
   10. **The rest and cleanup.** Whatever name table is left in `Lower` (genvar checks,
      modports, nettypes, interface port types: a typedef of an interface port's type,
      sv-test tnoc) moves to the compiler. `lower/mod.rs` doc and CLAUDE.md (Layout,
      Rules: "the lowering resolves no names") are rewritten for the new split; dead AST
      fields deleted. PLAN's Architecture picture updated.
      Docs DONE 2026-12-03: the lowering's module doc, CLAUDE.md and the Architecture
      picture describe the new split; `FX_R4CHECK` and `tests/r4check.py` are gone (they
      compared nothing any more); no AST field is unused. Left: the tables named above.
      Interface port types DONE 2026-12-03: `typedef port.T name;` is `TypeKind::
      IfaceMember`, resolved in the scope of the interface instance the port connects;
      an array of instances takes one interface instance for every element, or an
      interface instance array as large element by element, and an interface array port
      a part of an interface array (`arr[m:l]`). tnoc now elaborates, then runs out of
      memory inlining its nested function calls in codegen (not looked into yet).
      Nettypes DONE 2026-12-03: a nettype is a typedef with `Typedef::nettype`; the
      compiler makes a declaration of it a net with one driver (`nettype_of`), so nettypes
      of packages and imports work. Kept in the lowering, as source-order facts and not
      lookups: the genvar checks (a loop variable declared as a genvar before, not reused
      by a nested loop) and the modport names an interface declares. R4 is done.

2. **Documentation and code quality.** DONE 2026-12-03. Every item (module, type, field,
   variant, function, method, constant) has a doc comment; `missing_docs` and
   `clippy::missing_docs_in_private_items` are enabled for the workspace
   (`[workspace.lints]`), so new code keeps it (`cargo clippy` warns). The default clippy
   lints pass. Cleaned up on the way: nested tuples became named types (edge groups,
   inertial updates, array elements, event controls, block declarations, cover bin
   transitions), oversized AST variants are boxed, the AST re-exports the syntax tree's
   identical enums, duplicated helpers are shared, dead code went (a display prefix, a JIT
   callback, VCD and edge-group fields), stale or misplaced docs are fixed, and the
   lowering no longer hands the compiler pseudo calls: `ExprKind::SizeCast` (was
   `$__cast`), `ExprKind::DelayList` (`$__delays`, `$__pathdelays`) and `Stmt::NoMatch`
   (`$__unhandled_if/case`) are AST nodes.
   Left (to do when the code around them changes):
   - compiler-internal pseudo calls the compiler makes and reads itself: `$__ticks`,
     `$__str`, `$__strbits`, `$__toreal`, `$__tostring`, `$__tag_check`, `$__pattern`
     (`$__process_*` stay: the `std` package's interface to the simulator);
   - expressions compared through their `Debug` text (`format!("{e:?}")`: assertion leaves
     and `$past` registers, the pairing of `c ? a : b` array elements, constraint
     variables): `Expr` needs `Eq`/`Hash` without locations (its `f64` literal is the
     obstacle);
   - specializations keyed by text (`Classes::specs`) and raw pointers as identity keys
     (`*const Stmt`, `*const Expr`, `*const Declarator` in `Code` and `Subr`);
   - process-global state in the front end (`FILES`, `LINE_MAPS`): fine for one design per
     process, in the way of compiling two in one;
   - `#[allow(clippy::too_many_arguments)]` on functions whose arguments are the operands
     of one instruction (VM stores, heap and associative-array ops, `new_signal`,
     `sub_call`, `scan`).

3. **sv-tests features, by tests won**, in this order (84 left; about 11 are not to be
   won: they need what the standard forbids or their files are missing):
   - invalid code accepted (2): an automatic variable in an NBA's event control in a
     subroutine never called (item 5), a non-constant attribute value (attributes are
     dropped by the lexer).
   - data types: queues, dynamic and associative arrays as members of unpacked structs
     (4; they need a deep copy on every struct copy), a name of a block variable used
     before its process (`sub.i`).
   - interfaces: a virtual interface with parameter values, clocking signals with input
     and output skews (tnoc: elaborates, then runs out of memory in codegen).
   - randomization (~15): `rand_mode`, `constraint_mode`, `randomize(null)`, `disable
     soft`, whole-array constraints, constraints on members of rand objects, rand struct
     members.
   - assertions (~16): sequence local variables (the automata cannot hold them: an
     engine with attempt threads), `expect`, clocks inside sequences, `until`, assertions
     in procedures, `bind`, `@seq`.
   - real subroutine calls (item 6): `ref` of waiting tasks, `process::suspend`.
   - checkers, covergroups, `extern forkjoin`.
   - DPI (7) needs a C interface: last.
   `let` works in modules only (not in packages or blocks).
4. **Known bugs**: DONE 2026-12-03: 2-state members of a 4-state unpacked struct start as
   0 and stores turn x/z into 0 (`Sigs::two_state_parts`, also in class properties);
   selects of a vector class property with a range other than `[w-1:0]` go through its
   layout (`$flat:n`, the bits as `[w-1:0]`). Left: a part-select of such a member
   (`s.i[3:0] = 'x` keeps x), and bit selects of the elements of an array property
   (rejected as before).
5. **sv-tests invalid code** (3 accepted that must fail, see item 3): errors in
   subroutines and class methods that are never called (they are never compiled: check
   them without emitting code, or compile and drop).
6. **Real subroutine calls and dynamic waiters** (A3): needed for `ref` as a real
   reference, `process::suspend`/`resume`, recursion from `join_any`/`join_none` branches
   with shared variables (see Unsupported), waits on run-time
   targets other than event properties (`vif.clk`), VPI callbacks and MCP conditional
   breakpoints. The gate for UVM. (Event properties wait through per-object waiter lists,
   `EvOp::Arm`.)
7. **UVM** (157 sv-tests, run with `-DUVM_NO_DPI`). The package compiles in about 2 s
   (calls deeper than 4 go through subroutines, static initializers share a process).
   The whole library compiles; the first UVM tests pass (a run compiles for about 12 s:
   large processes, see A3). A fork that a recursive call reaches again (`start` forks
   `body()`, which starts child sequences) starts the branch processes already compiled,
   bound to the inner call's variables (`Instr::Bind`). Virtual interfaces work
   (`vif.rs`). A `ref` argument of a task that waits works when it is a variable of the
   calling automatic subroutine (copy in and out is then the same as a reference). Tests
   stop at: memory (with shared functions and tasks, A3 (1),
   16.12--property-interface-uvm runs in under 5 s; processes over 2000 ops are
   interpreted), the run phase, which never starts (UVM's `PH_TIMEOUT` at 9200 after the
   connect phase: 16.7--sequence-uvm, 16.12--property-interface-uvm), a
   parameterized class first used after a virtual call that could
   reach it was compiled (6: virtual calls through a table would remove this). Some
   compile to about 1.7 GB before stopping (over the 2 GB cap of `tests/svtests.py` they
   crash): the large processes need less memory. Error lines
   in the test file are reported far past its end (line numbers after the library's
   includes). Fix the blockers one at a time, each with a test. Reproduce with the command `tests/svtests.py` builds for a `uvm` test (e.g.
   chapter-16/16.10--property-local-var-uvm.sv).
8. **Deviations copied from Icarus** (`DEVIATIONS.md`): switch to the standard where a test
   needs it.
9. **Debug front ends**: report the Surfer bugs upstream; MCP over HTTP, MCP history queries,
   CDSP arrays, port directions and diagnostics; interactive watch/conditional breakpoints.
10. **Performance** (one instructions check after runtime changes; deeper work when speed
   matters again): `notify` (largest item), a timing wheel for `Sim::future`, wide ops that
   leave the JIT, inline resolution of multi-driver nets, the A3 instance checks.
11. **Outputs and Verilog-2005 rest**: FST, VCD of arrays, `$dumpvars` arguments; VPI (A4),
    configurations and libraries, timing checks, SDF.
12. **Multi-threading** (A5): last; pays off only on large designs.

## Architecture changes ahead
- **A3. Real calls, dynamic waiters.** NEXT (decided 2026-11-27), in this order:
  (1) subroutines compiled once into the program and called from any process with a frame
  per call, instead of a copy per call path in each process (the UVM memory and JIT time).
  Done (`unit.rs`): a method, or a recursive or deeply nested call, of a function without
  timing, fork, `disable` or process-starting system tasks, and a class method task
  without a `disable` by name (it may wait and fork), runs its shared subroutine (`Program::units`:
  `SaveUnit`, `CallUnit`, `RetUnit`), interpreted on the generic path. Its temporaries are
  memory of its own; each call is an activation whose frame is swapped in when it runs
  (recursion, other processes in the same unit). A process that waits inside keeps its
  chain of calls (`Sim::unit_susp`) and its pc at the `CallUnit`, which continues the call;
  waits inside units are dynamic waiters (`UNIT_PROC` controls, `Sim::unit_waiters`). A
  unit's fork branches are processes bound to the activation that started them
  (`Sim::ubinds`): its frame is swapped in when they run and kept until the last one ends
  (`Sim::unit_refs`). A unit that fails (a fork reached again in recursion) leaves its fork
  branches as empty processes. Left: module tasks
  (a call cannot be disabled by name yet) and module functions with fork: inlined, the
  branches of a call made again from the same place (a loop) see the newer call's
  automatic variables, then lowering units to fast ops / the JIT if
  they get hot;
  (2) virtual calls and `randomize()` dispatch through a per-class table (no "used after a
  virtual call" restriction, an open class set); then decide on (3) a precompiled UVM
  library: a saved, relocatable program fragment for the non-parameterized code, the
  parsed library for specializations, JIT code cached per process shape.
  Process instances are done. Calls nested deeper than
  `SUB_DEPTH` (4) are subroutines of the process (`CallSub`/`RetSub`, saved temporaries;
  an automatic one also saves its variables). Left: module tasks
  shared between processes (each process compiles its own copy), virtual calls through a table instead of a chain
  of class compares per call site, array outputs and unpacked array results of such
  calls, and a per-signal list of dynamic waiters next to the static fan-out (a flag
  keeps the static path fast).
- **A4. VPI** (cocotb): a handle tree from the hierarchy model, get/put value through the
  force-mask path, value-change callbacks as dynamic waiters, region hooks in the scheduler.
- **A5. Multi-threading**: needs per-thread scratch (a base pointer in the JIT ABI),
  per-thread NBA queues merged in a fixed order, parallel work only for processes without
  system tasks.
- **Heap**: nothing is freed (strings, objects); reference counts or a collector when a
  testbench needs it.
- **CDSP later**: checkpoints and re-simulation for history, setting values, attributes;
  upstream proposals (4-state values, incremental `query_interval`).
- **Watch**: elaboration and codegen run per instance; measure on a large netlist.

## Testing
- `tests/suite/<area>/*.v` (`tests/suite.sh`, in `cargo test`): every test in all three modes
  (default, `--no-jit`, `--no-fuse`); self-checking (`PASSED`) or `// expected` with a
  checked-in `.expected` (`--bless` writes it: review it). Behaviour from the standard. The
  `verilog` area holds the former Icarus diff tests (outputs taken from Icarus).
- Pitfalls: fork branches start last to first (a trigger for another branch needs `#0`);
  `join_any` leaves the other branches running; a port without a direction inherits the
  previous one (`ref int a, int b`: b is ref); a task argument is context-determined by the
  port width.
- Parser snapshots: `crates/ferrooxide-front/tests/parse/` (`--dump-ast`), bless with
  `FX_BLESS=1`.
- sv-tests: `tests/svtests.py [--baseline] [--tags] [--filter RE]`; no test worse than the
  baseline after a step. `tests/parsecheck.py` runs the parser alone over sv-tests, the Icarus
  regression suite (as a corpus) and real designs.
- `bench/`: benchmarks; `perf stat -e instructions,cycles` with the `speed` profile.

## Performance notes
CPU cycles (`perf stat`, `speed` profile, 2026-11-20, median of three):

| benchmark | Icarus | ferrooxide JIT | `--no-jit` | speed-up |
|-----------|-------:|---------------:|-----------:|---------:|
| `bench/cpuish.v` (32 lanes LFSR+ALU, 200k cycles) | 33.6 G | 2.60 G | 4.33 G | 12.9x |
| `bench/mixed.v` (comb chain, 128-bit datapath, memory, FSM, 300k cycles) | 13.2 G | 0.68 G | 1.13 G | 19.4x |

With a full VCD dump the lead is 10-14x. Profile (2026-11-14): `Sim::notify` 25-36 %, JIT code
25-39 %, `advance_steps` 12-19 %, generic instructions 7-10 %, the future queue up to 7.5 %.
Cycles move by up to ±4 % between builds with identical instruction counts (code layout):
compare instructions too.

## Debug front ends (reference)
- **CDSP** (https://cxxrtl.org/protocol.html, v0.14.0): NUL-terminated JSON over TCP/Unix
  sockets; `cdsp.rs` runs the simulation in chunks of 10-40 ms and checks commands between
  time steps; history in `rt/history.rs` (one change log, budget `FX_HISTORY_MB`). Values are
  two-state in the protocol (x→1, z→0).
- **Surfer as client**: needs all scopes in one `list_scopes`, answers strictly in order,
  re-queries `[0, latest]` after every status change. Surfer 0.7.0 shows no live waves
  because of two bugs (stale `cached_time_range`, `signal_id` not implemented for CXXRTL),
  fixed locally in `/projects/surfer`, to report upstream.
- **MCP** (`--mcp`, JSON-RPC 2.0 over stdio): load, lint, run, step, values, force/release,
  watch, breakpoints, trace; results small and bounded, errors with locations.

## Differences from Icarus (the former reference)
- A ranked combinational process runs before the other waiters of a change.
- Some net updates are immediate in Icarus; here only `assign z = a`-style aliases.
- An event-controlled NBA (`x <= @(e) v`) updates after the event, as the standard says.
- Unpacked arrays of opposite directions pair from the left (7.6).
- The VCD is not byte-identical (variable order, port codes, net kinds).

## Unsupported (known)
Kept up to date as features stop short.

SystemVerilog data and testbench:
- Function results of several unpacked dimensions (as local variables of subroutines);
  an unpacked array result in a continuous assignment or a method call.
- `ref` arguments are copied in and out; calls where that differs from a reference are
  rejected (a task with ref arguments that can wait, a ref argument whose variable the
  subroutine also names) [sv-tests chapter-7/queues/persistence]. Needs A3.
- `process`: `suspend`/`resume`; `process::self().kill();` as a statement.
- A subroutine that calls itself from a branch of its own fork: with `join_any` or
  `join_none` the branches of the inner calls get a copy of the call's variables at the
  fork (the call may return first), so the caller and they do not see each other's later
  writes; a block with variables around the fork, or static variables in the fork block,
  are rejected.
- `$sscanf`/`$fscanf` into a `string` variable with a conversion other than `%s`/`%c`
  (a run-time error).
- unpacked array members of unpacked structs are laid out as packed arrays of their
  elements (`$size` & co. and `%p` see a packed array); real, string and unpacked-struct
  elements; type keys in patterns of unpacked arrays; queues, dynamic and associative
  arrays as members.
- fixed-size arrays of structs as class properties; writes to a member of a
  struct property at a run-time index (`obj.s.a[i] = v`) or to a tagged union property's
  member; fixed-size arrays of queues, arrays of queues as
  class properties or ports, `%p` of an element array (`$display("%p", a[k])`), queue ports, `%p` of unpacked
  structs, associative arrays and class handles, array methods of associative,
  multi-dimensional and struct arrays, foreach over class handle keys (the key
  variable is a vector), queue element writes with `<=` (done at once).
- classes: `->>` of an event property, events of a subroutine or module assigned to an
  event property, queues and dynamic arrays of events; assignments through a call's result
  (`C::get().v = 1`), an untyped `mailbox`, members of
  `P::f().p`, whole array properties (but for an
  initializer pattern), class handle
  ports, NBAs to properties, `rand_mode`, `constraint_mode`,
  `disable soft`, constraints on the elements of rand dynamic arrays and
  queues, real/string rand properties, constraints on members of rand object properties (global constraints,
  18.5.9; such objects are randomized on their own), rand arrays of handles,
  `randomize(null)`.
- randsequence: productions that return values or use themselves (it is expanded), `rand
  join` of productions with arguments, alternatives or `return`; the `rand join` weight
  does not bias the interleaving (each is equally likely).
- programs run in the Active region; no implicit `$finish` when all program blocks end.
- `static` variables at the top level of an automatic subroutine; multi-dimensional arrays as
  subroutine arguments; array arguments of recursive calls.
- slices with run-time bounds, `$is_signed`.
- nested modules with ports instantiated from outside; multi-dimensional interface port
  arrays; modport directions are not enforced.
- virtual interfaces: an access through a `null` handle reaches the interface's last
  instance (no error); `virtual X #(params)`.
- assignments to properties of a package's class handle (`P::c.x = 1`); `import` in
  subroutines and in blocks of a package that exports names.
- `.triggered` only on events declared in a module; `iff` only on a whole event control.
- an event control on class properties only with all its events on them (not with
  signals, not in an intra-assignment control); it wakes at each property write.
- join_none / join_any branches forked in a loop keep the automatic variables of that
  pass from the fork on: a write of the parent to them after a branch has started is not
  seen by it.
- a class declared in a class; attribute values are not checked (the lexer drops
  attributes).
- nets of a nettype with a resolution function, nettypes
  from packages; interconnect nets connect only 4-state ports of their own width.
- `type(e)` of expressions other than variables and operators on them.
- assertions: inside procedures, local variables of sequences and properties, match items,
  `first_match`, `nexttime`/`always`/`eventually`/`until`/`accept_on` & co., `#-#`/`#=#`,
  `case` properties, strong sequences, several clocks, `.triggered`/`.matched` of sequences,
  `expect`, clocking blocks with clocking signals; a deferred assertion run several times
  in one activation reports only the last outcome. Global clocking: only the module's own
  block (not one of an enclosing module), the `_gclk` functions only in assertions clocked
  by it; an assertion with future values (`$future_gclk`, `$rising_gclk`, ...) decides an
  attempt at the next tick (its action blocks run then, and `disable iff` is that of the
  next tick).
- DPI; a compound assignment in an expression to a target with
  side effects (`(x[i++] += 1)`).
- streaming concatenations: fixed-size unpacked arrays, associative arrays, and queues or
  dynamic arrays of reals, strings or class handles as items; `with` after the first
  queue or dynamic array of a target.
- tagged unions: `unique case matches` and `unique`/`priority if` with a pattern, a
  pattern in a case item's guard, patterns of arrays, a cast of a `tagged` expression
  (`T'(tagged m v)`); pattern matching only of variables; a real or string member of an
  unpacked tagged union is read without the tag check.
- `->>` with a delay or event control, `->>` of an event that is no module's;
  `$typename` of structs, unions, anonymous enums, parameterized classes (20.6.1 gives
  no form for a specialization) and dynamic types.
- strings are never reclaimed; non-UTF-8 bytes of a `string` print as U+FFFD; `%v` in
  `$sformatf`.

Verilog / scheduling:
- nets with several drivers, `wand`/`tri1`, strength drivers and `assign z = m[i]` update in
  the combinational settle.
- strength values on nets (`%v`, `trireg`), `$countdrivers`, specify
  paths on inout ports and conditional paths, timing checks, SDF, force on array elements.
- `$sscanf` details (x/z digits, `%t`, reals, partial failures); `$value$plusargs` warnings.
- hierarchical names of variables in a named block of a later process.
- `` `line `` only sets `` `__LINE__ `` / `` `__FILE__ ``.
- `$dumpvars` scope/level arguments, `$dumplimit`, `$dumpports`, FST, VCD of arrays.
- multi-dimensional arrays as ports and in whole-array assignments, array ports of another
  shape, a timing control in a whole-array assignment; VPI; configurations and libraries.
- recursion copies frames (slow for deep recursion).
- inout port expressions; port expressions add a delta step.
- interactive/MCP `force` of an aliased net (`assign z = a`) forces the source.
