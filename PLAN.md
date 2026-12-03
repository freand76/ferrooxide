# ferrooxide — plan

## Goals
- IEEE 1364-2005 Verilog and a usable SystemVerilog (1800-2017) subset: RTL and testbenches.
- Full 4-state semantics and the IEEE stratified event scheduler.
- **≥10x Icarus (vvp) throughput** on typical RTL + testbench workloads. Icarus is the
  baseline for speed only.
- The standard is the reference for behaviour (since 2026-11-25; before, the output matched
  Icarus). Coverage is measured with chipsalliance *sv-tests* (`tests/svtests.py`), behaviour
  is checked by our own suite (`tests/suite`). The departures from the standard once copied
  from Icarus were all removed on 2026-12-03.
- One command, no intermediate files: `ferrooxide tb.v dut.v` parses, elaborates, compiles
  (milliseconds) and simulates.

## Status (2026-12-03)
- sv-tests: 5038 of 5112 (98.6%); all of chapters 5, 6, 11 and 20 outside UVM. Baseline in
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
- R4 (2026-12-03): the compiler resolves all names and types (typedefs, enums, classes and
  their specializations, packages, `$unit`, imports and exports, nettypes, interface port
  types); the lowering only desugars, keeping no name tables but the genvar checks and the
  modport names (source-order facts). AST nodes carry a `Loc` (file, line, column).
- Known bugs (2026-12-03): 2-state members of 4-state unpacked structs (also in class
  properties) start at 0 and drop x/z; selects of vector class properties with a range
  other than `[w-1:0]` go through their layout.
- Documentation and code quality (2026-12-03): every item has a doc comment, enforced by
  `missing_docs` and `clippy::missing_docs_in_private_items` (`[workspace.lints]`); the
  default clippy lints pass; tuples became named types, dead code and duplicated enums and
  helpers went, and the lowering's pseudo calls are AST nodes (`ExprKind::SizeCast`,
  `ExprKind::DelayList`, `Stmt::NoMatch`).
- sv-tests invalid code (2026-12-03): none accepted any more. Subroutines never called are
  compiled once for their errors and dropped (block variables of an automatic one are
  automatic there too); attribute instances before module items are parsed
  (`Item::Attributes`) and their values checked to be constant.
- Queue, dynamic and associative array members of unpacked structs (2026-12-03): a
  member holds the array's handle; a change through the member changes a copy and stores
  it back, so struct copies (assignments, arguments, queue elements) never share an
  array. The UVM 1.2 examples get past `uvm_component` (now: covergroups, a base class
  declared after its subclass).
- Unpacked struct keys of associative arrays (2026-12-03, `KeyKind::Value`): the key is
  the value (strings interned), with the contents of its array members; an assignment
  pattern key has the key type. Processes with named blocks that declare variables
  compile first, so other processes can name them (`sub.i`); the start order stays the
  source order (`proc_seq`).
- Clocking blocks (2026-12-03): sampled inputs (`#1step`, `#d`), synchronous drives with
  output skews and `##n`, `@(cb)`, `##n` of the default clocking, also through interface
  instances and virtual interfaces (`vif.cb.x`), expanded into processes and statements by
  the compiler (`clocking.rs`).
- Process: own test suite in three modes (no other simulator needed), parser snapshots,
  sv-tests runner with baseline, regenerated sv-tests (`make generate-tests`, Python
  requirements in a scratch venv).

## Next (in priority order)
UVM must run eventually (item 4): new work keeps it possible. In particular, class
features must work per specialization and for classes declared later, and the event/wait
machinery must not assume static targets only (A3).

1. **sv-tests features, by tests won**, in this order (74 left; about 11 are not to be
   won: they need what the standard forbids or their files are missing):
   - interfaces: a virtual interface with parameter values (tnoc: elaborates, then runs
     out of memory in codegen).
   - randomization (~15): `rand_mode`, `constraint_mode`, `randomize(null)`, `disable
     soft`, whole-array constraints, constraints on members of rand objects, rand struct
     members.
   - assertions (~16): sequence local variables (the automata cannot hold them: an
     engine with attempt threads), `expect`, clocks inside sequences, `until`, assertions
     in procedures, `bind`, `@seq`.
   - real subroutine calls (item 3): `ref` of waiting tasks, `process::suspend`.
   - checkers, covergroups, `extern forkjoin`.
   - DPI (7) needs a C interface: last.
   `let` works in modules only (not in packages or blocks).
2. **Known bugs**: a part-select of a vector member with a range other than `[w-1:0]` of
   a class property (`s.i[3:0] = 'x` keeps x); bit selects of the elements of an array
   property (rejected).
3. **Real subroutine calls and dynamic waiters** (A3): needed for `ref` as a real
   reference, `process::suspend`/`resume`, recursion from `join_any`/`join_none` branches
   with shared variables (see Unsupported), waits on run-time
   targets other than event properties (`vif.clk`), VPI callbacks and MCP conditional
   breakpoints. The gate for UVM. (Event properties wait through per-object waiter lists,
   `EvOp::Arm`.)
4. **UVM** (157 sv-tests, run with `-DUVM_NO_DPI`). The package compiles in about 2 s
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
   reach it was compiled (4: virtual calls through a table would remove this). Some
   compile to about 1.7 GB before stopping (over the 2 GB cap of `tests/svtests.py` they
   crash): the large processes need less memory. Error lines
   in the test file are reported far past its end (line numbers after the library's
   includes). Fix the blockers one at a time, each with a test. Reproduce with the command `tests/svtests.py` builds for a `uvm` test (e.g.
   chapter-16/16.10--property-local-var-uvm.sv).
5. **Debug front ends**: report the Surfer bugs upstream; MCP over HTTP, MCP history queries,
   CDSP arrays, port directions and diagnostics; interactive watch/conditional breakpoints.
6. **Performance** (one instructions check after runtime changes; deeper work when speed
   matters again): `notify` (largest item), a timing wheel for `Sim::future`, wide ops that
   leave the JIT, inline resolution of multi-driver nets, the A3 instance checks.
7. **Outputs and Verilog-2005 rest**: FST, VCD of arrays, `$dumpvars` arguments; VPI (A4),
    configurations and libraries, timing checks, SDF.
8. **Code quality leftovers** (when the code around them changes):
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
9. **Multi-threading** (A5): last; pays off only on large designs.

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
- `shortreal` in a struct member, class property or queue/dynamic/associative array
  element: holds a double (only variables, arguments and results are single precision).
- associative arrays with unpacked struct keys: `foreach` only over array variables (not
  members or properties); arrays nested in a key's array members compare by handle; a
  named block variable named by a process that itself declares a named block and comes
  before it.
- clocking blocks: an input skew of `#0` (Observed region), skews with an edge, outputs
  of expressions other than a variable's name (and of nets), properties and sequences
  declared in a clocking block, clocking blocks in modports; a process woken by the raw
  clock in the same time step as the block's event may run before the block samples
  (`@(posedge clk) ##1` then counts that event).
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
  elements; type keys in patterns of unpacked arrays. Queue, dynamic and associative
  array members: of structs and unpacked arrays (as elements); `==` of structs holding
  them compares the arrays' handles, not their elements; a change through the member
  copies the whole array (slow for long arrays changed often).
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
  `expect`; a deferred assertion run several times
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
