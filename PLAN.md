# ferrooxide — plan

## Status (2026-12-09)
- sv-tests 5099/5109 (99.8%), baseline `target/svtests-baseline.res`; chapters 5, 6, 11, 20
  complete outside UVM. 10 left, all apparently unwinnable (need what the standard
  forbids, or files missing or not matching).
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
   - assertions: local variables beyond fixed distances (needs an engine with attempt
     threads). Multiclocked sequences and properties are done (`lower/assert.rs`
     `clocked_seq`/`clocked_prop`, `assert.rs` `wait_on_clocks`, the clock flowing in
     `prop_def`); left: several leading clocks without an outer one, sampled value
     functions under several clocks.
   - `ref` of waiting tasks (needs item 3).
   - Done: `extern [forkjoin]` subroutines of interfaces with `task port.t()` bodies
     (`Stmt::Exported`, `call.rs` `exported_call`: the bodies found by the port's instance
     at the call; several only for `forkjoin`, run as a fork). Checkers are done: an instance is the body expanded as a named generate block,
     formals bound to actuals as for named sequences (`lower/checker.rs`, checker frames
     in `Sva::env`).
   - covergroups: done as a class per covergroup (`lower/cover.rs`; leftovers under
     "Unsupported (known)").
   - DPI beyond declarations: see item 10.
2. **Known bugs**: none listed. (The check of uncalled subroutines inlines methods, units
   being off there; it stops quietly past `CHECK_BUDGET` instructions per subroutine, so
   an error deep in a huge uncalled body may go unreported.)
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
   run-time targets (`vif.clk`), VPI callbacks, MCP conditional breakpoints, branches of
   `join_any/none` forks in inlined automatic calls (each call an activation whose frame
   they keep: `PState::call_autos`; a branch shares it in place until the next activation's
   `Evict`). Left: module tasks shared between processes (and disabling a call by name);
   virtual calls and `randomize()` via per-class tables (removes "used after a virtual
   call" for specializations, and the second elaboration a parameterized class used late
   costs: `late_used_classes`); unpacked array outputs of recursive or deeply nested calls (results
   are done: one value of all words through `RetSub`, `result_array_var`; methods with array
   results or outputs are inlined, never units); the per-signal dynamic waiter
   list beside the static fan-out (`Sim::dyn_waiters`, filled by `Instr::WatchRef`) is
   used for unit refs only: also for other run-time targets; units to fast ops/JIT when
   hot; then decide on a precompiled UVM library.
4. **UVM** (168 sv-tests, `-DUVM_NO_DPI`; reproduce with the command `tests/svtests.py`
   builds for a `uvm` test). 164 pass. Unwinnable: uvm_c_stimulus_bl_example (it
   calls C code the runner never builds), 16.7--sequence-and-uvm (the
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

    Done (levels 1 and 2, declarations and calling C): `import "DPI-C"` at file scope,
    in packages, modules, interfaces and generate blocks, with `pure`/`context`,
    `c_name =`, prototype arguments without names (`arg#N`, see `TfPort::name`).
    - Lowering (`lower/items.rs` `dpi_import`): an automatic subroutine whose body is
      `Stmt::Foreign` (C name, ports with their types as written: chandle and shortreal
      kept). `export "DPI-C"` is ignored.
    - Compiler (`foreign.rs`): the body becomes one `SysTask::Dpi` over the formals'
      variables (the call copies actuals in and out as for any subroutine, so inlined
      calls, units and process subroutines all work). The C function is found with
      `dlsym` when the body compiles; without it the body is the `$fatal` "has no
      implementation" (at the call only). C types per H.7.4 (`rt::dpi::CType`).
    - Runtime (`rt/dpi.rs`, `vm/foreign.rs`): one entry type with 16 integer-class and
      8 double arguments (x86-64 SysV, AArch64: separate register files, extra integer
      arguments in order on the stack), float as the low half of a double register.
      Small values by value, outputs/inouts by pointer, packed vectors as 32-bit chunks /
      {aval, bval} pairs, strings as NUL-terminated copies, C's stdout flushed after
      each call. `svdpi.h` (`rt/src/svdpi.h`, own declarations) with the bit/part
      select functions and `svDpiVersion`, exported from the binary (`-rdynamic`).
    - CLI (`crates/ferrooxide/src/foreign.rs`): `-sv_lib name` / `-sv_root dir`, `.so`
      files, `.c`/`.cc`/`.cpp` files compiled into a temporary library (`$CC`/`$CXX`)
      with `svdpi.h` beside them.
    - Checks: result types (35.5.5), `pure` with outputs or on a task (35.5.2), no
      constant-function calls of imports.
    Tests: `subr/dpi_*.v` (C files beside them via `// args:`), `tests/dpi` (cli.rs,
    `-sv_lib`); parser snapshot `parse/dpi_import`.

    Fixed-size unpacked array arguments: a pointer to a C array of the elements in the
    layouts above, the left index first (H.7.5; `DpiArg::elems`, `order` for descending
    ranges and several dimensions). Test `subr/dpi_array.v`.

    Open arrays (`int a[]`, 35.5.6.1): the formal is a dynamic array (an output made
    an inout in the lowering, so it has the actual's size); C gets an `svOpenArrayHandle`
    (`rt::dpi::OpenArray`, the elements copied in and back as for a fixed-size array) with
    the H.12 functions (`svLeft` .. `svSizeOfArray`, `svGetArrElemPtr`, the bit/logic
    element get/put functions, their `1` forms). Test `subr/dpi_open_array.v`.

    Context (35.5.3, H.9): each call makes the scope of the import's declaration
    current (`DpiCall::scope`, a registry in `rt::dpi` that also holds every instance
    for `svGetScopeFromName`); `svGetScope`/`svSetScope`, `svGetNameFromScope`,
    `svPutUserData`/`svGetUserData`. Test `subr/dpi_context.v`.

    Exports (35.7): `Item::DpiExport`; with foreign code loaded each exported function
    becomes a shared unit (`foreign.rs` `dpi_exports`, `Program::dpi_exports`, one per
    instance). The CLI finds the exports in the AST and first builds and loads a C shim
    (`rt::dpi::export_shim`, `$CC`): each export takes the most integer and float
    arguments and calls `fx_dpi_export` (`vm/foreign.rs`), which picks the instance of the
    current scope (or the only one), stores the inputs into the unit's formals, runs it
    with `call_unit` in the importing process's place (its unit chain saved) and writes
    outputs and the result back. Strings given to C live until the outermost foreign call
    returns. Exported tasks too (C gets 0: not disabled). Waiting (35.6): in a design
    that exports tasks, an imported task called outside shared subroutines runs its C
    code on a thread of its own (`dpi_task_call`, `Sim::dpi_tasks`); the threads hand
    over strictly (`Req` over channels), so one side runs at a time. An export the
    foreign code calls runs on the simulator; if it waits, the process suspends on the
    import's instruction (the unit chain in `unit_susp`) and running it again continues
    the export, then the foreign code. An export that waits under an imported function
    or a task called in a unit stops the simulation (an error). Test
    `subr/dpi_export_wait.v`. The shim knows
    a real result from the function's type as written, typedefs followed. Test
    `subr/dpi_export_call.v`.

    Unpacked struct arguments (also as array elements and in exports): a pointer to a C
    struct of the members in their own C types, naturally aligned, nested structs inline
    (`DpiArg::members`, `size`; `CType::Struct`, passed as an array of one). Test
    `subr/dpi_struct.v`.

    Leftovers: an imported task waiting in an export from a class method (a unit chain
    under the import); a process killed or disabled while its import waits leaves the C
    thread blocked (no `svIsDisabledState`/`svAckDisabledState`, 35.9); C's thread-local
    storage differs between imported task calls; unpacked array arguments of exports;
    struct members that are arrays, unions, class handles or vectors of several packed
    dimensions; an export's C prototype is not checked against an import of the same C
    name; `svGetCallerInfo` gives 0 (no call site kept); open arrays have the bounds
    [0:n-1] (the actual's own ranges are lost in the copy to the dynamic array), one
    unpacked dimension (`int a[][]`), no open packed dimension (`bit [] a`); the variadic
    `svGetArrElemPtr` .. `svPutLogicArrElem` read one index (x86-64 and AArch64 Linux pass
    it where a fixed argument goes, not Apple AArch64); `svGetArrElemPtr2`/`3` and friends
    are missing. More than 16 integer or 8 real arguments; enum arguments as their base
    type (now by their resolved vector type); an import and an export of the same C name
    with different signatures (35.5.4).

    Level 3, the rest:
    - UVM's own C code (`uvm_dpi.cc`: regex matching, `uvm_hdl_*` backdoor through VPI,
      `uvm_dpi_get_tool_name`): needs VPI handle lookup (item 7, A4) for the HDL
      backdoor; until then UVM keeps `-DUVM_NO_DPI`.

    sv-tests: level 1 won basejump `*_dma`, `*_dpi_clock_gen`, `*_dramsim3`,
    `*_ramulator_hbm` and `generated/easyUVM/top` (its import is never called).
    `uvm_c_stimulus_bl_example` calls C code the runner never builds, so it cannot pass
    even with level 3. `cva6_tb_cv64a6_imafdc_sv39` passes since large arrays are sparse
    (its `tc_sram` has 2^25 64-bit words).

## Testing pitfalls
- Fork branches start last to first (trigger another branch after `#0`); `join_any` leaves
  branches running; a port without direction inherits the previous (`ref int a, int b`);
  task arguments are context-determined by port width.
- `tests/suite/verilog` holds former Icarus diff tests (outputs from Icarus).

## Unsupported (known)
Keep current as features stop short.

Data / testbench:
- Checkers: `rand` free variables (not parsed), output arguments, parameters, arrays of
  instances, instances in procedures, checkers declared in modules or packages; typed
  formals are not cast to their types; a checker variable hides an actual's name of the
  instance's scope; names in the body resolve in the instance's scope (not the checker
  declaration's).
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
- Sparse arrays (variables of 64 MB or more, `SignalInfo::sparse`, `vm/sparse.rs`): only
  element by element (no whole-array or slice assignment, comparison, port connection,
  initializer other than `'{default: constant}`), not automatic; an edge on one element
  (`@(posedge m[3])`) wakes on any change of the array.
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
  assignment; multi-dim arrays as subroutine arguments; array arguments of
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
  rand handles that constraints name are solved with the object only when their classes
  have no derived classes, only scalar rand properties and handles, no static
  constraints, constraints naming nothing the object's scope names otherwise, and no
  handle to them is null; otherwise they are randomized first, their members then state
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
  modport directions not enforced (nor `export`/`import` of subroutines: an `extern` one is
  found by name; `export task name(...)` prototypes in a modport are not checked). Virtual
  interface via `null` reaches the last instance;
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
  strong sequences, several clocks: joined by `##1` only, not inside repetitions or
  operands of sequence `and`/`or`/`intersect`/`throughout`/`within`, without sampled
  value functions or `$future_gclk`, no property with several leading clocks and no
  outer clock (`(@(a) p) and (@(b) q)`), `.triggered`/`.matched` of sequences;
  `expect` run by two processes at once (they share its state); a
  deferred assertion run several times per activation reports the last; global clocking
  only the module's own block, `_gclk` functions only in assertions clocked by it; future
  gclk values decide at the next tick. Sampled value functions: with a clocking event in
  an assertion of another clock, or outside a module item (their registers are hidden
  module items: no automatic variables, not in classes or packages); without one outside
  an assertion (not inferred from the procedure). `$inferred_clock`/`$inferred_disable`
  defaults of property arguments.
- DPI-C: see Next item 10 (leftovers of levels 2 and 3); compound assignment in an expression to a target with side effects.
- Streaming: fixed-size unpacked arrays, assoc arrays, queues/darrays of real/string/handle
  as items; `with` after the first queue/darray of a target.
- Tagged unions: `unique case matches`, `unique/priority if` with pattern, patterns in case
  guards, array patterns, `T'(tagged m v)`; matching only variables; real/string member of
  unpacked tagged union read without tag check.
- `->>` with delay/event control or of a non-module event; `$typename` of structs, unions,
  anonymous enums, dynamic types, of a specialization written in its argument
  (`$typename(C#(1))`; a typedef of it works); non-UTF-8 string bytes print as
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
