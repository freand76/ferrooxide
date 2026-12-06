# ferrooxide — plan

## Status (2026-12-05)
- sv-tests 5094/5112 (99.6%), baseline `target/svtests-baseline.res`; chapters 5, 6, 11, 20
  complete outside UVM. 18 left, ~11 unwinnable (need what the standard forbids, or files
  missing).
- Speed vs Icarus (cycles, `speed` profile): cpuish 13x, mixed 19x, real design 10-13x.
- Debug: `-i`, `--mcp` (JSON-RPC stdio), `--cdsp` (CXXRTL protocol, value history in
  `rt/history.rs`), `--vcd`/`--trace`, `--lint`.

## Design facts (not obvious from one file)
- Strings, queues, dynamic/assoc arrays, objects: one 64-bit handle (0 = empty/null),
  generic-path ops. Strings are interned (equal contents = equal handle); nothing on the
  heap is reclaimed except array copies replaced through struct members.
- Unpacked structs are flat bit vectors; real/string/class/array members are 64-bit leaves.
  An array member is changed on a copy that is stored back (struct copies never share).
- Assoc keys: `KeyKind::Int` (any width; >64 bits `AKey::Wide`), `Str`, `Value` (unpacked
  struct: words + contents of array members, layout in `Program::key_layouts`).
- Subroutines are inlined; deeper than `SUB_DEPTH` (4) they are process subroutines
  (`CallSub`); methods, recursive and deep calls of eligible functions/tasks are shared
  units (`unit.rs`, `Program::units`, frames per activation, interpreted).
- Processes with named blocks declaring variables compile first (so `blk.v` resolves);
  `proc_seq` keeps time-0 start order = source order within a scope.
- Time-0 order: ranked combinational processes first, then by scope (generate scopes,
  instances, own processes); `always_comb` bodies run from the Inactive region (see
  CLAUDE.md), and also on any change before that, so one can run twice at time 0.

## Next (in priority order)
Keep UVM possible: class features per specialization and for classes declared later;
wait machinery must not assume static targets (A3).

1. **sv-tests by tests won**:
   - assertions: several clocks (`@(c0) a ##1 @(c1) b`); local variables beyond fixed
     distances (needs an engine with attempt threads).
   - `ref` of waiting tasks (needs item 3).
   - checkers, `extern [forkjoin]` tasks of interfaces and `task port.t()` (all parsed, not
     elaborated).
   - covergroups: done as a class per covergroup (`lower/cover.rs`; leftovers under
     "Unsupported (known)").
   - DPI beyond declarations: see item 10.
2. **Known bugs**:
   - The check of uncalled subroutines (`check_uncalled_subs`) turns shared units off, so
     class methods are inlined: an uncalled package task that calls deep into UVM's
     register model (`c_reg_read`/`c_reg_write` of `uvm_c_stimulus_bl_example`, exported
     to C) compiles without bound and exhausts memory. Fix: in the check, call methods as
     units without keeping their code, or stop checking a body past a size bound.
3. **A3 real calls, dynamic waiters** (gate for UVM). First, file splits (pure moves, one
   commit each, suite + clippy): `rt/vm.rs` -> `vm/`, read sets -> `readset.rs`, functions
   & tasks -> `call.rs` done; real numbers -> `real.rs` when that code changes.

   Design note (review of calls, units and waiters, 2026-12-05):
   - Calls today, three kinds: inlined per call site (static variables: one instance per
     declaring scope; automatics re-initialized per call); deeper than `SUB_DEPTH` a process
     subroutine (`CallSub`, temporaries saved); methods, recursion and deep calls of eligible
     bodies a shared unit (code once, one fixed frame in memory, swapped per activation,
     interpreted; a waiting call keeps its chain in `unit_susp`). Module tasks are never
     units (disable by name).
   - Waiters: static fan-out (signal -> process, ctl, edge; a process wakes when its `wait`
     equals the ctl); dynamic lists beside it: `unit_waiters` per ctl (triggers still fixed
     signals), event-object waiters (`Arm`), `awaiters`, suspended processes. A wait on a
     run-time target (`vif.clk`) needs a per-signal dynamic list filled at the wait.
   - `ref`, in steps: (a) inlined call, actual a whole variable: bind the formal's name to
     the actual's signal while the body compiles (no copy); (b) a select with a run-time
     index: a new symbol kind, base signal + index frozen at the call; (c) heap actuals
     (queue/array elements, properties): a run-time reference (handle, index) with load and
     store instructions; 7.10.3 needs elements to outlive their removal (queue storage);
     (d) units compile the body once, so every `ref` formal there is (c)-style. Copy
     in/out stays for what a step does not cover, with today's rejections.
   Then: `ref` (a), (b) with struct members, (c) for queue/darray variables, (d) for
   formals of plain bits types done (not yet assoc. elements, properties, members of heap
   elements; in units: `@*` or nonblocking writes through the formal, other formal types,
   process subroutines), recursion from `join_any/none` with shared variables, waits on
   run-time targets (`vif.clk`), VPI callbacks, MCP conditional breakpoints. Left: module
   tasks shared between processes (and disabling a call by name), module functions with
   fork (branches of a call repeated from the same place see the newer call's automatics);
   virtual calls and `randomize()` via per-class tables (removes "used after a virtual
   call" for specializations, and the second elaboration a parameterized class used late
   costs: `late_used_classes`); array outputs/unpacked results of unit calls; the per-signal dynamic waiter
   list beside the static fan-out (`Sim::dyn_waiters`, filled by `Instr::WatchRef`) is
   used for unit refs only: also for other run-time targets; units to fast ops/JIT when
   hot; then decide on a precompiled UVM library.
4. **UVM** (168 sv-tests, `-DUVM_NO_DPI`; reproduce with the command `tests/svtests.py`
   builds for a `uvm` test). 158 pass. Left: apb_protocol_monitor and biquad_example
   (their file lists hold only interfaces: "no top-level module found"; whether an
   uninstantiated interface is a top-level instance needs the standard's answer, today
   interfaces never are), uvm_register_spi_bl_tb and uvm_tb_build_bl_tb (`randomize()
   with` constraining `spi_rb.ctrl.go_bsy.value`, three object levels down, finds no
   solution; the test then waits forever), uvm_c_stimulus_bl_example (the known bug in
   item 2; unwinnable anyway: it calls C code the runner never builds),
   uvm_param_vif_config_db (a static property of a class not found), a clock inside a
   sequence (16.13--sequence-multiclock-uvm). Unwinnable: 16.7--sequence-and-uvm (the
   assertion fails by the standard), uvm_alu_config_analysis (file list broken in its
   metadata), uvm_tb_build_ss_tb (imports a package compiled after it, 26.3). Error lines
   in the test file are reported past its end.
5. **Debug front ends**: Surfer bugs upstream (stale `cached_time_range`, `signal_id` for
   CXXRTL; fixed locally in `/projects/surfer`); MCP over HTTP and history queries; CDSP
   arrays, port directions, diagnostics; interactive watch/conditional breakpoints.
6. **Performance** (only an instructions check after runtime changes for now): `notify`
   (biggest), timing wheel for `Sim::future`, wide ops leaving the JIT, inline multi-driver
   resolution, A3 instance checks. Cycles vary ±4% with layout: compare instructions too.
7. **Outputs / Verilog-2005 rest**: FST, VCD of arrays, `$dumpvars` arguments, VPI (A4:
   handle tree, put via force-mask path, callbacks as dynamic waiters, region hooks),
   configurations/libraries, timing checks, SDF.
8. **Maintenance** (when the code around them changes):
   - compiler pseudo calls: `$__ticks`, `$__str`, `$__strbits`, `$__toreal`, `$__tostring`,
     `$__tag_check`, `$__pattern` (`$__process_*` stay: the `std` package's interface);
   - `format!("{e:?}")` as expression identity (assertion leaves, `$past` registers,
     `c ? a : b` array pairing, constraint variables): `Expr` needs `Eq`/`Hash` without
     locations (`f64` literal is the obstacle);
   - `Classes::specs` keyed by text; raw pointers as keys (`*const Stmt/Expr/Declarator`
     in `Code`, `Subr`);
   - front-end globals `FILES`, `LINE_MAPS` (block compiling two designs in one process);
   - `#[allow(clippy::too_many_arguments)]` on instruction-operand functions;
   - heap reclamation (refcounts/GC) when a testbench needs it; measure per-instance
     elaboration/codegen on a large netlist.
9. **Multi-threading** (A5): per-thread scratch (base pointer in JIT ABI), per-thread NBA
   queues merged in fixed order, only processes without system tasks. Last.
10. **DPI-C** (IEEE 1800-2017 clause 35, annexes H and I). Wanted for testbenches with C
    models; sv-tests gain little (the runner builds no C code).

    Done (level 1, declarations): `import "DPI-C"` at file scope, in packages, modules,
    interfaces and generate blocks, with `pure`/`context`, `c_name =`, and prototype
    arguments without names (named `arg#N`, see `TfPort::name`). The lowering
    (`lower/items.rs` `dpi_import`) makes each import an automatic subroutine whose body
    is `$fatal` "DPI-C function X has no implementation"; `export "DPI-C"` is ignored.
    Tests: `subr/dpi_import.v`, `subr/dpi_import_call.v`, `subr/dpi_export.v`; parser
    snapshot `parse/dpi_import`.

    Level 1 checks still missing (all compile-time errors from 35.5): return types
    other than void, byte, shortint, int, longint, real, shortreal, chandle, string,
    scalar bit/logic; `pure` with output/inout arguments or on a task; an import and an
    export of the same C name with different signatures (35.5.4); an export naming a
    subroutine not declared in that scope (35.7); constant-function calls of imports.

    Level 2, calling C (about a week):
    - Loading: `-sv_lib name` / `-sv_root dir` (IEEE 1800-2017 35.3 command-line
      convention), `dlopen`ed with `RTLD_GLOBAL` (`libc` is already a dependency of the
      CLI); each import's C name resolved with `dlsym` at elaboration end: a missing
      symbol is an error at the first call only (an uncalled import needs no code), as
      now. Keeping the single-command goal: `.c`/`.cc`/`.cpp` files on the command line
      are compiled with `cc -shared -fPIC -I<svdpi.h dir>` into a temporary library.
    - Lowering: keep the `$fatal` body only as the fallback; carry the import (C name,
      `pure`/`context`, task or function) on `SubroutineDecl` (new field) instead, so the
      compiler emits a call instruction instead of inlining the body.
    - Compiler/runtime: a new generic-path `Instr::DpiCall { import, args, ret }`
      (not in fast ops or the JIT: those fall back as for other generic instructions);
      the VM converts arguments, calls through a per-signature stub, converts results
      and copies outputs back. Stubs: Cranelift-made (the `jit` feature is the default;
      `--no-jit` is a run-time switch, so stubs can still be made there) or a small set
      of hand-written signature classes (on x86-64 SysV and AArch64, integer and float
      arguments use separate register files, so a stub per (ints, floats, return
      class) count covers all small-value signatures up to the register limits).
    - Argument mapping (annex H.7): input small values by value (byte/shortint/int/
      longint as C ints, real double, shortreal float, chandle `void*` = the 64-bit
      value, string `const char*`, scalar bit/logic `svBit`/`svLogic` u8 with 0,1,2=z,
      3=x); output/inout by pointer; packed bit vectors `svBitVecVal*` (32-bit chunks),
      packed logic `svLogicVecVal*` ({aval, bval} per 32 bits: same encoding as our
      value/unknown planes, 00=0 10=1 01=z 11=x, so only regrouping 64-bit plane words
      into interleaved 32-bit pairs); fixed unpacked arrays and unpacked structs as C
      arrays/structs of those element layouts. Strings are interned heap handles: pass
      a NUL-terminated copy that lives until the call returns; a returned `const char*`
      is copied and interned. Results with x/z in a 2-state destination become 0.
    - `svdpi.h` (annex I) shipped in the repo (own declarations), and the functions it
      declares exported from the `ferrooxide` binary as `#[no_mangle] extern "C"`, with
      `-Wl,--export-dynamic` (build.rs `rustc-link-arg-bins`) so loaded libraries
      resolve them: bit/part selects (`svGetBitselBit`, `svGetPartselLogic`, ...),
      `svDpiVersion`, `svGetNameFromScope`/`svGetScopeFromName`.
    - Tests: suite tests need a C compiler at test time: either `.c` files beside the
      `.v` (picked up through a `// c: x.c` header in `tests/suite.sh`) or a `cli` area
      test that builds its library first.

    Level 3, the rest (weeks):
    - Open arrays (`int a[]`, `bit [] a` in an import, 35.5.6.1): `svOpenArrayHandle`
      with the H.12 query/access functions (`svLow`, `svSize`, `svGetArrElemPtr`,
      `svGetBitArrElem`, ...). Our dynamic arrays and queues are heap handles: the handle
      points at a descriptor (element type, bounds, data pointer) built for the call;
      writes through it must reach the heap array (copy back after the call, or expose
      the heap storage directly when its layout matches).
    - `context` imports: `svGetScope`/`svSetScope`/`svPutUserData`/`svGetUserData`
      (35.5.3); the scope is the instance of the import's declaration, so a call site
      needs its scope id (already known for `%m`).
    - Exports (35.7): C calls a function of the design synchronously. The loaded library
      references the exported names, so the symbols must exist before `dlopen`: generate
      a small C shim per design (each export forwards through a function-pointer table to
      the VM) and build/load it first with `RTLD_GLOBAL`. The VM must be re-entrant: an
      exported function runs as a shared unit (`unit.rs`, own frame) to completion inside
      the foreign call, with `svSetScope` choosing the instance.
    - Exported tasks that consume time, called from an imported task (35.6): the C stack
      must be suspended at the wait. Run each imported task call on its own stack (a
      coroutine crate such as corosensei, or a thread with hand-off) and park it like a
      waiting unit (`unit_susp`). Needs item 3 (real calls, dynamic waiters) first.
      Also `disable` of such a call: `svIsDisabledState`/`svAckDisabledState` (35.9).
    - UVM's own C code (`uvm_dpi.cc`: regex matching, `uvm_hdl_*` backdoor through VPI,
      `uvm_dpi_get_tool_name`): needs exports, `context`, and VPI handle lookup (item 7,
      A4) for the HDL backdoor; until then UVM keeps `-DUVM_NO_DPI`.

    sv-tests: level 1 won basejump `*_dma`, `*_dpi_clock_gen`, `*_dramsim3`,
    `*_ramulator_hbm` and `generated/easyUVM/top` (its import is never called).
    `uvm_c_stimulus_bl_example` calls C code the runner never builds, so it cannot pass
    even with level 3. `cva6_tb_cv64a6_imafdc_sv39` gets
    past its imports and then aborts ("memory allocation of 2147483648 bytes failed"):
    `tc_sram`'s `init_val` needs ~2 GB, the runner caps the address space at 2 GB and
    our own cap (`FX_MAX_MEM_MB`, 2048) lets the allocation through; it elaborates with
    more memory. Fix: sparse storage for large unpacked arrays, or at least a clean
    error instead of the abort (the cap should leave room for the rest of the process).

## Testing pitfalls
- Fork branches start last to first (trigger another branch after `#0`); `join_any` leaves
  branches running; a port without direction inherits the previous (`ref int a, int b`);
  task arguments are context-determined by port width.
- `tests/suite/verilog` holds former Icarus diff tests (outputs from Icarus).

## Unsupported (known)
Keep current as features stop short.

Data / testbench:
- Covergroups (`lower/cover.rs`): `ref` arguments, transition bins, cross bins
  (`binsof`/`intersect`, `ignore_bins` of a cross), bins from set expressions or with
  `with` filters, arrays of wildcard bins, `$` bounds in bin arrays, `default sequence`,
  coverpoints with a data type, `@@` block events, `extends` (1800-2023); coverpoint and
  cross methods and options (`cg.cp.get_coverage()`, only weight, at_least,
  auto_bin_max per item), `get_coverage(covered, total)` arguments, `strobe`; automatic
  bins of an enum count 2^width values, not its constants; a wide automatic bin filled
  only by ignored values still counts, and overlapping ignore ranges are counted twice;
  `$get_coverage` and the `$coverage_*` functions still report no coverage.
- `shortreal` in struct members, properties, array elements holds a double.
- Assoc arrays with unpacked struct keys: `foreach` only over array variables; arrays
  nested in a key's array members compare by handle. A process naming `blk.v` of a later
  block fails if it also declares a named block itself.
- Unpacked array members of unpacked structs are packed arrays of their elements (`$size`,
  `%p`); not of real/string/struct elements; no type keys in patterns of unpacked arrays.
  `==` of structs with array members compares handles; a member change copies the array.
- Clocking blocks: input skew `#0`, edge skews, outputs other than a variable name (and
  nets), properties/sequences inside, clocking in modports; a process woken by the raw clock
  in the block's time step may run before sampling.
- Function results with several unpacked dims; unpacked array result in a continuous
  assignment or method call; multi-dim arrays as subroutine arguments; array arguments of
  recursive calls; `static` at top level of an automatic subroutine.
- `ref` in an inlined call is a reference when given a whole variable, an element, bit or
  part select or whole struct member of one (indexes frozen at the call), or an element of
  a queue or dynamic array variable; other actuals (associative array elements, elements of
  array properties or of arrays of arrays, parts of struct members, members of queue
  elements or properties, unpacked arrays, nets) and calls through process subroutines are
  copied in and out, and calls where that differs are rejected (steps (c)-(d) of the A3
  note). A class method (shared unit) holds a reference for a `ref` formal of a plain bits
  type, given a variable, a select of one or a queue element (others are copied); a unit
  whose `@*` reads such a formal, that writes one with a nonblocking assignment or that has
  one of another type copies them all. A wait on one wakes on any write to the variable it
  refers to (or, for an element of an array no variable holds, any element or property
  write) and looks at the value again: changes undone in the same time step are missed.
- `process`: `process::self().kill();` as a statement.
- Recursive call from its own `join_any/none` fork: inner branches get a copy of the
  call's variables; blocks with variables around the fork or static fork-block variables are
  rejected. Forks in a loop keep that pass's automatics (later parent writes unseen).
- `$sscanf`/`$fscanf` into `string` with conversions other than `%s`/`%c`; `$sscanf` x/z
  digits, `%t`, reals, partial failures; `$value$plusargs` warnings.
- Writes to `obj.s.a[i]` or `obj.r[k].a[i]` at a run-time index or to tagged union
  property members; fixed-size arrays of queues; arrays of queues as properties or ports;
  queue ports; `%p` of elements of arrays, multi-dimensional unpacked arrays, unpacked
  structs, assoc arrays, class handles; array methods of assoc/multi-dim/struct arrays;
  foreach over class handle keys (key is a vector); queue element writes with `<=`
  (immediate).
- Classes: `->>` of event properties; events of subroutines/modules assigned to event
  properties; queues/darrays of events; `C::get().v = 1`; untyped `mailbox`; members of
  `P::f().p`; whole array properties as subroutine arguments or of more than one
  dimension; class handle ports; NBAs to properties; real/string rand properties; rand
  arrays of handles. A class declared in a class. A specialization (`C #(x)`, not the
  defaults) first used after a virtual call that could reach it was compiled (rejected).
- Randomization: a disjunction guides the values through one of its parts at random per
  attempt (no search); soft constraints that conflict: after each 1000 attempts the
  lowest of priority that failed is dropped (not a search for the best set); objects of
  rand handles that constraints name are randomized first, their members then state
  variables (a few rounds; no joint solution); rand members of packed structs and unions,
  randc unpacked struct members, multi-dimensional rand arrays of unpacked structs; a
  rand array member of a struct is one variable (constraints on its elements are only
  checked); `disable soft` under conditions on random variables; `rand_mode()` of an
  element of a rand array. Elements of rand darrays/queues: constraints only at constant
  indexes or in a `foreach` over the array, not on arrays of handles; elements get values
  in index order after the other variables (one naming a later element sees its old
  value); the array keeps its new size and elements when there is no solution.
- randsequence: productions returning values or recursive; `rand join` with arguments,
  alternatives, `return`; `rand join` weight ignored.
- Programs run in Active region; no implicit `$finish` when programs end.
- Slices with run-time bounds; `$is_signed`; `type(e)` beyond variables and operators.
- `bind` into one instance or a list of instances (only into all instances of a module).
- Nested modules with ports instantiated from outside; multi-dim interface port arrays;
  modport directions not enforced. Virtual interface via `null` reaches the last instance;
  parameter values of virtual interface types are not checked.
- `P::c.x = 1`; `import` in subroutines and in blocks of a package that exports names;
  `$unit::name` (IEEE 1800-2017 3.12.1).
- `@seq` in a generate block or naming generate-scope signals; `.triggered` only on module
  events; `iff` only on a whole event control; event controls on
  class properties only if all events are on them (wakes at each property write).
- Nettypes with resolution functions or from packages; interconnect only 4-state ports of
  own width.
- Assertions: in procedures, one attempt per tick however often the procedure reaches
  it, automatic variables of the procedure not frozen (16.14.6.1), no flush when the
  procedure runs again in the time step; local variables read after a part of variable
  length (a range, a repetition, a sequence instance) or assigned other than by `v = e`;
  subroutine calls of match items in a consequent, a negation or a condition's branch, or
  in a sequence written in the assertion (not a named one); `$past` in action blocks
  other than in call arguments; match items, `first_match`,
  `nexttime`/`always`/`eventually`/`accept_on` & co., `until` of
  non-boolean operands, `s_until`, `#-#`/`#=#`, `case` properties,
  strong sequences, several clocks, `.triggered`/`.matched` of sequences; `expect` run by two
  processes at once (they share its state); a
  deferred assertion run several times per activation reports the last; global clocking
  only the module's own block, `_gclk` functions only in assertions clocked by it; future
  gclk values decide at the next tick. Sampled value functions: with a clocking event in
  an assertion of another clock, or outside a module item (their registers are hidden
  module items: no automatic variables, not in classes or packages); without one outside
  an assertion (not inferred from the procedure). `$inferred_clock`/`$inferred_disable`
  defaults of property arguments.
- DPI-C calls (declarations only; calling an import ends the simulation, see Next item
  10); compound assignment in an expression to a target with side effects.
- Streaming: fixed-size unpacked arrays, assoc arrays, queues/darrays of real/string/handle
  as items; `with` after the first queue/darray of a target.
- Tagged unions: `unique case matches`, `unique/priority if` with pattern, patterns in case
  guards, array patterns, `T'(tagged m v)`; matching only variables; real/string member of
  unpacked tagged union read without tag check.
- `->>` with delay/event control or of a non-module event; `$typename` of structs, unions,
  anonymous enums, parameterized classes, dynamic types; non-UTF-8 string bytes print as
  U+FFFD; `%v` in `$sformatf`.

Verilog / scheduling:
- Multi-driver nets, `wand`/`tri1`, strength drivers, `assign z = m[i]` update in the
  combinational settle; immediate net updates only for `assign z = a` aliases.
- Strengths on nets (`%v`, `trireg`), `$countdrivers`, specify paths on inouts and
  conditional paths, timing checks, SDF, force on array elements.
- `` `line `` only sets `__LINE__`/`__FILE__`.
- `$dumpvars` scope/level, `$dumplimit`, `$dumpports`, FST, VCD of arrays (VCD not
  byte-identical to other tools).
- Multi-dim whole-array assignments; array ports of another shape connected to anything
  but a (sub)array of the same element count, inout array ports of another shape, of
  real/string elements; timing control in a whole-array assignment; methods of elements
  of packed arrays of enums (`v[2].name()`); VPI; configurations and libraries.
- Recursion copies frames (slow when deep). Inout port expressions; port expressions add a
  delta step. Interactive/MCP `force` of an aliased net forces the source.
