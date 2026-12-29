# ferrooxide — plan

## Status (2026-12-09)
- sv-tests 5095/5109 (99.7%), baseline `target/svtests-baseline.res`; chapters 5, 6, 11, 20
  complete outside UVM. 14 left, all apparently unwinnable (need what the standard
  forbids, or files missing or not matching; 4 CVA6 configurations, since the sv-tests
  update of 2026-12-09, lack `cva6_config_pkg` in their file lists). Ibex
  `ibex_simple_system` runs its four example programs (`tests/ibex.sh`).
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

1. **Assertion engine** (`rt/assert.rs`: threads with frames of local variables; the
   compiled loop `Begin`/`Run`/`Next`/`Feed` evaluates the frames a step asks for, the
   step is retried until none is missing; same-tick reads of assigned locals substituted
   at build time, `subst_edge`; `first_match` regions with tokens in the frame; strong
   sequences fail in a `final` process at the end; procedural attempts queued with their
   captured automatic variables; an assertion whose attempts are all decided at their
   first tick, `AssertDef::instant`, is evaluated from the leaves without attempts). Left:
   the items under "Unsupported (known)"; merging identical attempts (unbounded `always`
   starts one per tick that never ends; none in Ibex, whose attempts end within a tick).
2. **Known bugs**: none listed. (The check of uncalled subroutines stops quietly past
   `CHECK_BUDGET` instructions per subroutine, so an error deep in a huge uncalled body
   may go unreported.)
3. **A3 real calls, dynamic waiters** (gate for UVM). Calls are inlined per call site,
   process subroutines deeper than `SUB_DEPTH` (`CallSub`), or shared units (methods,
   recursion, deep eligible calls: code once, frame swapped per activation, interpreted;
   module tasks never). Waiters: static fan-out plus dynamic lists (`unit_waiters`,
   `Arm`, `awaiters`, `Sim::dyn_waiters` via `Instr::WatchRef`). `ref` steps: (a) whole
   variables, (b) selects frozen at the call, (c) heap actuals as run-time references,
   (d) units: every `ref` (c)-style; (a), (b), (c) for queue/darray variables and (d) for
   plain bits types are done. Left:
   - `ref` of assoc elements, properties, members of heap elements; in units: `@*` or
     nonblocking writes through the formal, other formal types, process subroutines;
     `ref` of waiting tasks;
   - module tasks shared between processes (and disabling a call by name);
   - virtual calls and `randomize()` via per-class tables (removes "used after a
     virtual call" and the second elaboration of late classes, `late_used_classes`);
   - unpacked array outputs of recursive or deeply nested calls;
   - dynamic waiters for all run-time targets (`vif.clk`), not only unit refs;
   - units to fast ops/JIT when hot; then decide on a precompiled UVM library.
   File split left: real numbers -> `real.rs` when that code changes.
4. **UVM** (168 sv-tests, `-DUVM_NO_DPI`; reproduce with the command `tests/svtests.py`
   builds for a `uvm` test): 164 pass, the other 4 are unwinnable. Error lines in the
   test file are reported past its end. UVM's C code (`uvm_dpi.cc`) works with
   `-DVERILATOR` (item 7); the sv-tests runner keeps `-DUVM_NO_DPI` on purpose (no score
   to gain, no C++ build per test, as the other simulating runner does).
5. **Debug front ends**: Surfer bugs upstream (stale `cached_time_range`, `signal_id` for
   CXXRTL; fixed locally in `/projects/surfer`); MCP over HTTP and history queries; CDSP
   arrays, port directions, diagnostics; interactive watch/conditional breakpoints.
6. **Performance** (only an instructions check after runtime changes for now): Ibex
   (`tests/ibex.sh --stats`) runs ~35k clock cycles/s (RV32IMC, ~300 activations a cycle)
   and ~7k with `SecureIbex` (lockstep, ~1300 activations a cycle; `dit_test` 108 s).
   Concurrent assertions still take most of it: with `-DVERILATOR` (assertions compiled
   out) `dit_test` simulates in 42 s, `hello_test` in 0.12 s instead of 0.39 s (0.8 s
   before instant assertions); what is left is their processes (one activation per
   assertion and tick), leaf evaluation and sampling. Verilator (5.055, same source and wrapper) is
   ~15x faster than that again (`dit_test` 2.7 s) but builds 16-40 s before running;
   `notify` (biggest), timing wheel for `Sim::future`, wide ops leaving the JIT, inline multi-driver
   resolution, A3 instance checks. Cycles vary ±4% with layout: compare instructions too.
7. **Outputs / Verilog-2005 rest**: FST, VCD of arrays, VPI, configurations/libraries,
   timing checks, SDF. VPI so far (`rt/vpi.rs`, `vm/vpi.rs`, headers and the variadic
   functions in C, `vpi_user.h`, `vpi_shim.c`; tests `vpi/`): from foreign code the
   simulator runs (DPI-C calls, callbacks, system task calls, startup routines), objects by
   name and index (signals, array elements, bits, instances), the instance tree and the nets
   and variables of a scope, properties, values in every format, deposit, force and release
   (a library naming `vpi_put_value` makes every signal forceable), time, errors,
   `vpi_printf`, `vpi_control(vpiFinish)`, declared ranges (vpiLeftRange/vpiRightRange),
   `tf_dofinish` (`veriuser.h`); `vlog_startup_routines` of every loaded library, run before
   compiling; `vpi_register_systf` (tasks; int, real, time and sized functions; compiletf at
   the start, sizetf when compiled; signals named whole as arguments are the signals, others
   values; call handles, `vpi_put/get_userdata` per call site); callbacks (`Sim::vpi`,
   called between active processes, after the writing regions, at the end of the time step):
   cbValueChange (compared with the last value seen), cbAfterDelay, cbAtStartOfSimTime
   (absolute time), cbReadWriteSynch, cbReadOnlySynch, cbAtEndOfSimTime, cbNextSimTime,
   cbEndOfCompile, cbStart/EndOfSimulation; delayed puts (inertial ones replace the object's
   pending inertial put; no delay: the NBA region); x/z put to 2-state variables become 0;
   string variables put with vpiStringVal; vpiRange and indexing of every unpacked and
   packed dimension (subarrays, packed arrays of structs as vpiPackedArrayVar); escaped
   identifiers named as declared; callback handles reused once the callback ends (releasing
   one does nothing); int/byte/shortint/longint/bit/time/enum/struct/union variable
   types; parameters (`Program::params`: by name, `pkg::name`, iterated, vpiLocalParam,
   vpiConstType), generate blocks, named blocks and packages as scopes, part selects; ports
   (`Program::vpi_ports`: in order, direction, index, value, vpiLowConn); reasons for events
   that do not happen here are accepted and never called. UVM's C code works with its
   VPI-only backend (`-DVERILATOR` for `uvm_dpi.cc`): HDL backdoor read, deposit and part
   selects, command line, regular expressions (that backend refuses force and release). Left
   (A4): arguments of system tasks as expressions (vpiOperation without operands), their
   values only during the call, vpiHighConn of ports, generate scope arrays
   (vpiGenScopeArray), array parameters, chandle variables (vpiLongIntVar), arrays of
   structs or enums (vpiReg), vpiReturnEvent and cancelling events, exports called from
   callbacks, cbForce/cbRelease/cbStmt, the changed element's index, members of unpacked
   structs (vpiMember; an unpacked struct reads as one packed value), gate and primitive
   instances (vpiPrimitive). The regression of a test framework that drives designs through
   VPI passes but for those two.
8. **Maintenance** (when the code around them changes):
   - compiler pseudo calls: `$__ticks`, `$__str`, `$__strbits`, `$__toreal`, `$__tostring`,
     `$__tag_check`, `$__pattern` (`$__process_*` stay: the `std` package's interface);
   - `format!("{e:?}")` as expression identity (assertion leaves and values, `$past`
     registers, `c ? a : b` array pairing, constraint variables): `Expr` needs
     `Eq`/`Hash` without locations (`f64` literal is the obstacle);
   - `Classes::specs` keyed by text; raw pointers as keys (`*const Stmt/Expr/Declarator`
     in `Code`, `Subr`);
   - front-end globals `FILES`, `LINE_MAPS` (block compiling two designs in one process);
   - `#[allow(clippy::too_many_arguments)]` on instruction-operand functions;
   - heap reclamation (refcounts/GC) when a testbench needs it; measure per-instance
     elaboration/codegen on a large netlist.
9. **Multi-threading** (A5): per-thread scratch (base pointer in JIT ABI), per-thread NBA
   queues merged in fixed order, only processes without system tasks. Last.
10. **DPI-C** (clause 35, annexes H and I): levels 1 and 2 done (`lower/items.rs`
    `dpi_import`, compiler `foreign.rs`, `rt/dpi.rs`, `vm/foreign.rs`, CLI
    `crates/ferrooxide/src/foreign.rs`; tests `subr/dpi_*.v`, `tests/dpi`). Left:
    - C thread-local storage differs between imported task calls;
    - open array arguments of exports; struct members that are unions, class handles,
      dynamic arrays or arrays of unpacked structs; unpacked struct members that are arrays
      of real, string or class handles (not only for DPI);
    - open arrays: several unpacked dimensions (at most 3) and the actual's bounds only
      for a whole fixed-size array variable (a dynamic array: one dimension, [0:n-1]; a
      select: copied, [0:n-1]); no open packed dimension; the variadic accessors read
      their indexes as fixed arguments (not Apple AArch64);
    - exports (and imports in a build without the JIT) take at most 16 integer or 8 real
      arguments.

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
- Assertions: in procedures, automatic variables of types that are not integral, and a
  multiclocked one takes its queued attempts at a tick of any clock; local variables of
  types that are not integral, arrays, `local inout`/`local output` formal arguments,
  sampled value functions of them; an initializer reading another local variable of its
  declaration sees it unassigned; match-item call arguments of non-integral types
  (evaluated when the call runs, not with local variables); `$past` in action blocks
  other than in call arguments; `until` of non-boolean operands; asynchronous
  `accept_on`/`reject_on` read the condition's current value when it changes (not its
  sampled value); `disable` of an assertion's label; several clocks: joined by `##1`
  only, not inside repetitions or operands of sequence `and`/`or`/`intersect`/
  `throughout`/`within`, without `$future_gclk`; `.matched` only in sequences; unbounded
  `always`/`s_eventually` keep each attempt to the end of simulation (the work grows with
  the ticks);
  `expect` run by two processes at once (they share its state); a
  deferred assertion run several times per activation reports the last; global clocking
  only the module's own block, `_gclk` functions only in assertions clocked by it; future
  gclk values decide at the next tick. Sampled value functions: with a clocking event in
  an assertion of another clock, or outside a module item (their registers are hidden
  module items: no automatic variables, not in classes or packages); without one outside
  an assertion (not inferred from the procedure). `$inferred_clock`/`$inferred_disable`
  defaults of property arguments.
- DPI-C: see Next item 10.
- Compound assignment in an expression to a target with side effects.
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
- `$dumplimit`, `$dumpports`, FST, VCD of arrays (VCD not byte-identical to other
  tools); `$dumpvars` adds what further calls name only in the time step of its first
  call; variables of subroutines (inlined per call site) appear as variables of the
  calling scope, once per call site, and not as `$scope task`/`function`.
- Multi-dim whole-array assignments; array ports of another shape connected to anything
  but a (sub)array of the same element count, inout array ports of another shape, of
  real/string elements; an element of a net array driven by a variable output port and
  another driver; array ports connected to a concatenation or conditional; timing control
  in a whole-array assignment;
  methods of elements of packed arrays of enums (`v[2].name()`); configurations and
  libraries.
- Recursion copies frames (slow when deep). Inout port expressions; port expressions add a
  delta step. Interactive/MCP `force` of an aliased net forces the source.
