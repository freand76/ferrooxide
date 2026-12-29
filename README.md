# ferrooxide

A fast, 4-state, event-driven Verilog simulator written in Rust, with a JIT compiler.

The name is made up: a play on *ferric oxide*, better known as rust, the language it is
written in.

One command, no separate compile step: `ferrooxide tb.v dut.v` parses, elaborates, compiles the
design to native code in milliseconds and simulates it. The reference for behaviour is the
standard (IEEE 1364-2005 and 1800-2017); the chipsalliance
[sv-tests](https://github.com/chipsalliance/sv-tests) suite measures how much of it is covered.
Icarus Verilog serves only as the baseline for speed.

```sh
cargo build --release
target/release/ferrooxide tb.v dut.v
```

## Performance

CPU cycles (`perf stat`) on the same machine, Icarus Verilog 14 (`iverilog` + `vvp`) vs ferrooxide:

| benchmark | Icarus | ferrooxide `release` | ferrooxide `speed` (LTO) | speed-up (`release` / `speed`) |
|-----------|-------:|---------------------:|-------------------------:|-------------------------------:|
| [`bench/cpuish.v`](bench/cpuish.v): 32 lanes of LFSR + ALU + accumulator, 200k clock cycles | 35.0 G | 2.78 G | 2.73 G | 12.6x / **13x** |
| [`bench/mixed.v`](bench/mixed.v): combinational chain, 128-bit datapath, memory, FSM, 300k cycles | 13.9 G | 0.77 G | 0.74 G | 18x / **19x** |

Both simulators produce the same output. (Measured 2026-12-09, median of three runs.)

`release` is the usual `cargo build --release`; `speed` is a release build with link-time
optimisation (slower to build, a few percent faster), for measurements:

```sh
cargo build --profile speed
perf stat -e cycles target/speed/ferrooxide bench/cpuish.v
```

How: 4-state values as (value, unknown) word pairs with a 2-state fast path; processes lowered to
specialised ops and JIT-compiled per *shape* (identical processes of different instances share
native code); temporaries in registers; combinational logic evaluated once per settle in rank
order (and fused into fewer processes); clocked processes on the same edge run as one group;
element-level sensitivity for arrays; ports collapsed onto the signals they connect to. See [PLAN.md](PLAN.md) for details and measurements.

## Language support

Verilog-2005 plus common SystemVerilog:

- modules, ANSI and non-ANSI ports, `parameter`/`localparam` with overrides, `generate`
  for/if/case, gate primitives, hierarchical names
- `wire`/`reg`/`integer`/`time`, SV `logic`/`bit`/`int`/`byte`/`shortint`/`longint`,
  vectors of any width, packed multi-dimensional vectors, multi-dimensional unpacked arrays
- SystemVerilog `typedef`, `enum`, packed `struct`/`union` (member access at any depth, also
  at run-time indexes), casts (`T'(e)`, `8'(e)`, `signed'(e)`), `$bits(T)`, assignment
  patterns (positional, named, `default:`), packages, `import`, `pkg::name`, `$unit`
- `assign`, `initial`, `always`, `always_comb`, `always_ff`, `always_latch`, `final`
- blocking/non-blocking assignments (including `<= #d`), `if`, `case`/`casez`/`casex`,
  `for`/`while`/`do`/`repeat`/`forever`, `#` delays, `@` events, `wait`, named blocks + `disable`,
  `break`/`continue`, `++`/`+=`
- functions and tasks (inlined; recursive calls with saved frames), all operators with IEEE width/sign rules and x/z semantics
- `` `timescale `` (per module, fractional delays; without one 1ns / 1ns), `$time`/`$stime`/`$realtime`, `%t`
- `real`/`realtime` variables, arrays, parameters, task arguments and function results
- nets with several drivers (tri-state buses through `inout` ports, also on parts of nets),
  drive strengths (`assign (pull0, pull1) ...`), `wand`/`wor`/`tri0`/`tri1`/`supply0`/`supply1`,
  `pullup`/`pulldown`, `tran`/`tranif0`/`tranif1`, `wire real`, `` `default_nettype ``
- gate primitives, UDPs, arrays of gate and module instances, `defparam`, hierarchical names
  (reads, writes, parameters, task calls, `inst[2].sig`), `force`/`release`,
  `assign`/`deassign`
- `fork`/`join` (and SystemVerilog `join_any`/`join_none`, `disable fork`), named events
  (`event`, `->`, `@(ev)`), `disable` of named blocks and tasks in any process, `automatic`
  tasks and functions (per-call storage); processes woken together run in a fixed,
  deterministic order
- `$display`/`$write`/`$monitor`/`$strobe` (and their `b`/`h`/`o` and file variants),
  `$finish`, `$random`/`$urandom`/`$urandom_range`, `$signed`/`$unsigned`/
  `$clog2`, `$readmemh`/`$readmemb`/`$writememh`/`$writememb`, `$fopen` (modes)/`$fclose`,
  file input (`$fgetc`/`$fgets`/`$ungetc`/`$feof`/`$fscanf`/`$sscanf`/`$fseek`/`$ftell`/
  `$rewind`), `$sformat`/`$swrite`, `$timeformat`/`$printtimescale`,
  `$test$plusargs`/`$value$plusargs` (`+name=value` on the command line), `$error`/`$fatal`,
  `%f`/`%e`/`%g`
- gate, net and continuous-assignment delays (rise/fall/turn-off, inertial), `specify` path
  delays with `-gspecify`
- VCD output: `$dumpfile`, `$dumpvars`, `$dumpon`, `$dumpoff`; live waveforms over the CXXRTL
  debug server protocol (`--cdsp`)
- preprocessor: `` `define `` (with arguments), `` `ifdef ``/`` `ifndef ``/`` `elsif ``/`` `else ``, `` `include ``
- SystemVerilog testbench features: interfaces and modports, `program`, `string`, queues
  (also bounded), dynamic and associative arrays, unpacked structs, classes (properties,
  also arrays and queues, constructors, methods, `extends`/`super`, virtual methods,
  static properties and methods, extern and pure virtual methods, forward `typedef class`,
  static members through type parameters), arrays and queues of class handles,
  parameterized classes, constraints and `randomize()`, mailboxes, semaphores and
  `std::process` (`self`, `status`, `kill`, `await`), interface classes (`implements`),
  tagged unions and `matches`, `randcase`/`randsequence`, clocking blocks (also through
  interfaces and virtual interfaces), covergroups (coverpoints, bins, `illegal_bins`), DPI-C
  imports and exports, VPI (objects by name, the instance tree, values read, written,
  forced and released, callbacks, startup routines, user system tasks and functions,
  parameters, ports, generate blocks; enough for UVM's C code: `uvm_dpi.cc` compiled with
  `-DVERILATOR`, the backend that uses only VPI), array methods (`sort`, `find`, `sum`,
  ...), `string` parameters, `chandle`, `ref` arguments, `fork` in loops with `automatic`
  variables, `wait fork`, immediate assertions, `inside`, `foreach` (also over class members
  and strings), `unique`/`priority`, assignment patterns with type keys and replication
- concurrent assertions: `assert`/`assume`/`cover property`, `cover sequence`, all sequence
  and property operators (`first_match`, `intersect`, `throughout`, `within`, repetitions,
  `nexttime`/`always`/`eventually`/`until` and their strong forms, `#-#`/`#=#`,
  `accept_on`/`reject_on` and their synchronous forms, `case` properties), local variables,
  sequence end points (`.triggered`, `.matched`), named sequences and properties with
  arguments (also `local input`), default clocking, multiclocked sequences and properties,
  `disable iff`, assertions inside procedures (several attempts per time step, automatic
  variables captured), strong properties failing at the end of simulation,
  `$past`/`$rose`/`$fell`/`$stable`/`$changed`/`$sampled`; checkers; deferred assertions
  (`assert #0`, `assert final`); elaboration system tasks; streaming concatenations (`{<<8{a, b}}`, also as assignment targets)

Not yet: SDF and timing checks, FST, configurations and libraries, `%v` strength
display. Some of the features above stop short of the full standard; the full list is
"Unsupported (known)" in [PLAN.md](PLAN.md).
[sv-tests](https://github.com/chipsalliance/sv-tests) pass at 99.8% (5102 of 5111, run as its
ferrooxide runner runs them: `tests/svtests.py`). Of the 9 left, 4 are CVA6 configurations
whose file lists lack their configuration package, the rest need what the standard forbids or
files that do not match. The [Ibex](https://github.com/lowRISC/ibex) RISC-V
core's simple system (`ibex_simple_system`, about 150 Ibex and OpenTitan files) runs its
example programs, with the core's assertions checked (`tests/ibex.sh`).

## Usage

```
ferrooxide [options] <files...>
  -s <top>          top-level module (may be repeated; default: all uninstantiated modules)
  -D <name>[=val]   define a preprocessor macro
  -I <dir>          add an include directory
  -sv_lib <name>    load the DPI-C library <name>.so (under -sv_root); C/C++ sources (.c,
                    .cc, .cpp) on the command line are compiled into one first, with
                    svdpi.h to include ($CC/$CXX, default cc/c++), and .so files loaded
  -sv_root <dir>    the directory of -sv_lib libraries
  --max-time <t>    stop simulation after time t
  -q, --quiet       no startup summary on stderr (files, modules, signals, processes and the
                    parse / elaboration / native compile times)
  --stats           print timing and scheduler statistics to stderr
  --dump-code       print the compiled bytecode to stderr
  --no-jit          interpret the bytecode instead of compiling it to native code
  --no-fuse         do not fuse combinational processes
  -g2005            Verilog-2005 rules where SystemVerilog differs (default: SystemVerilog)
  -gspecify         apply specify path delays (ignored by default)
  -P<top>.<p>=<v>   value of parameter p of top-level module top
  -u                every file is a compilation unit of its own
  -gno-io-range-error  a port declared without a range whose net declaration has one is a
                    warning, -gio-range-error: an error (default: a warning for arguments of
                    tasks and functions, an error for module ports)
  -Werror           elaboration warnings are errors: exit status 1, nothing is simulated
  -pfileline=1      run-time warnings (queue operations) start with the source location
  --vcd <file>      write a VCD without $dumpvars in the testbench (all signals, or --trace)
  --trace <regex>   trace only signals whose hierarchical name matches (repeatable)
  --trace-all       trace every signal
  -i, --interactive interactive mode, see below
  --mcp             MCP server for AI agents (JSON-RPC on stdio), see below
  --cdsp [host:]port  live waveforms in a viewer (CXXRTL debug server protocol), see below
  --lint            check the design and exit (status 1 on findings), see below
  +<arg>            plusarg for $test$plusargs / $value$plusargs
```

### Tracing from the command line

`--vcd FILE` writes a VCD file without `$dumpfile`/`$dumpvars` in the testbench. `--trace REGEX`
(repeatable) limits it to signals whose full hierarchical name matches a regular expression; it
implies `--vcd dump.vcd`:

```
ferrooxide --vcd cpu.vcd --trace '^tb\.cpu\.(pc|ir)$' --trace 'alu\.' tb.v
```

A value is written only when it differs from the last one written for the signal (glitches inside
a time step are not dumped).

### Interactive mode

`ferrooxide -i <files>` compiles the design and then reads commands from stdin (a terminal, or
a script piped in):

```
fx> run 50ns             run to a time (ticks, or with a unit); `run +T` runs T more, `run` to the end
stopped at time 50
fx> print u1.q d         a signal by hierarchical name or unique suffix; radix b, o, d or h
top.q = 8'd4
fx> force q 8'h80        force a value until `release`; `set` assigns once
fx> step                 the current and the next time step
fx> list u1              signals whose name contains the text
fx> release q
fx> watch q d            print q whenever it changes during run/step
fx> break q 8'd5         stop when q becomes 5 (without a value: on any change)
fx> trace w.vcd 'u1\.'   start a VCD of the matching signals now; `trace off` / `trace on`
fx> quit                 run final blocks and exit
```

`help` lists the commands. `$display` output appears as the simulation runs.

### MCP server (for AI agents)

`ferrooxide --mcp [files...]` serves the same operations as the interactive mode as
[Model Context Protocol](https://modelcontextprotocol.io) tools over stdio, so an agent can
debug a design by running and probing it instead of reading logs or dumping waveforms:
`load_design`, `lint`, `run`, `step`, `status`, `get_values`, `list_signals`, `set_value`,
`force`, `release`, `watch`/`unwatch`, `add_breakpoint`/`clear_breakpoints`, `trace` (VCD of
signals matching regular expressions), `trace_control` and `finish`. The design's `$display`
output is returned with each result (at most 200 lines). Register it with an MCP client, e.g.:

```
claude mcp add ferrooxide -- /path/to/ferrooxide --mcp
```

### Live waveforms (debug server)

`ferrooxide --cdsp 6618 <files>` serves the simulation over the
[CXXRTL Debug Server Protocol](https://cxxrtl.org/protocol.html). A waveform viewer attaches
to it, runs and pauses the simulation and shows the history of any signal, with no VCD file and
no `$dumpvars`. With [Surfer](https://surfer-project.org):

```
ferrooxide --cdsp 6618 tb.v &
surfer cxxrtl+tcp://127.0.0.1:6618
```

Add `-i` to get the interactive console next to the server: `run`, `step`, breakpoints,
`force` and `print` work as in the interactive mode, and after each `run` or `step` the client
is told where the simulation stopped (e.g. a breakpoint hit) and refreshes. `quit` ends the
session.

The simulation starts paused after time 0. The value history of every signal is kept in
memory (`FX_HISTORY_MB`, default 512; changes after that are not recorded). The protocol's
value encoding is two-state, so x bits show as 1 and z bits as 0. Reals are 64-bit items
holding the IEEE double (show them with Surfer's 64-bit float format). Arrays are not listed
yet.

### Lint

`ferrooxide --lint <files>` elaborates the design without simulating and reports **incomplete
sensitivity lists**: a level-sensitive `always @(a or b ...)` block that reads a signal missing
from its list. Simulation only re-evaluates the block when a listed signal changes, but synthesis
builds combinational logic that follows every input, so simulation and hardware disagree.

```
tb.v:19: lint: incomplete sensitivity list: 'b' is read but not in the list (synthesis treats the block as combinational logic of all its inputs; use @*)
ferrooxide lint: 1 finding
```

Signals read inside called functions, memories and hierarchical references count; variables the
block assigns itself (temporaries), loop variables, edge-triggered blocks and `@*`/`always_comb`
are not reported.

It also reports **names that are SystemVerilog keywords** (`logic`, `bit`, `var`, `string`,
`interface`, ... : everything IEEE 1800 reserves beyond Verilog-2005). They are legal in
Verilog-2005, but SystemVerilog tools reject the code. Each name is reported once per module,
where it first appears.

Debugging: `FX_TRACE=<time>` prints every process activation from that time on,
`FX_GENSTATS=1` counts instructions that take the generic path.

## Testing

```sh
cargo test --release      # own suite, lint test, parser snapshots
tests/suite.sh [-v] [files|dirs]
tests/svtests.py          # chipsalliance sv-tests (in ~/projects/sv-tests or $SV_TESTS)
tests/ibex.sh [options]   # Ibex running its example programs (sv-tests' Ibex, RISC-V GCC)
tests/ibex.sh --verilator # the same, timed against Verilator on the same source
```

`tests/suite/<area>/*.v` is the test suite; `tests/suite.sh` runs every test with the JIT, the
interpreter (`--no-jit`) and without process fusion (`--no-fuse`). A test is self-checking
(prints `PASSED`) or is compared with a checked-in `<name>.expected`; expected behaviour comes
from the standard. `tests/svtests.py` runs sv-tests and compares the results with a baseline.

## How it is developed

ferrooxide is written by an AI coding agent (Anthropic's Claude, working in Claude Code),
directed by the author, who sets the goals, the priorities and the decisions between
alternatives. The work follows an ordinary software development process rather than
one-shot code generation:

- **Plan**: [PLAN.md](PLAN.md) holds the goals, the architecture, what is done, a
  prioritized list of next steps and the known gaps. It is updated as steps finish and
  when priorities change.
- **Architecture**: design decisions are written down before large features (the flat
  value memory, JIT per process shape, handles for dynamic data, process instances), with
  their costs and what they rule out.
- **Work in small steps**: each feature or fix is a step that ends in a commit: code, a test
  in the suite for each new behaviour (from the standard, never from another simulator), a
  parser snapshot for new syntax, and the full test suite in all three execution modes.
- **Review**: every step is checked against the regression measures before it is
  committed: the own suite, the parser snapshots and the sv-tests baseline (no test may get
  worse); benchmark cycles after changes to the scheduler or the JIT.
- **Analyze**: failures are grouped by cause (sv-tests error tables, profiles, real designs)
  to choose what to work on next by what it wins.
- **Refactor**: when adding features gets slow, the structure is reviewed and rebuilt in
  steps that change no behaviour (for example the separate IEEE 1800 parser and lowering,
  types in the compiler, spans on expressions).
- **Re-plan**: priorities change with what the measurements show and what the author
  decides (for example dropping Icarus as the reference for behaviour in favour of the
  standard and sv-tests).

## Structure

| crate | contents |
|-------|----------|
| `ferrooxide-front` | preprocessor, lexer, IEEE 1800 parser (syntax tree), lowering to the AST |
| `ferrooxide-compile` | elaboration (parameters, hierarchy, generate, port collapsing, types), code generation |
| `ferrooxide-rt` | 4-state ops, scheduler, interpreter, JIT (code generation with [Cranelift](https://cranelift.dev)), process fusion, VCD, value history |
| `ferrooxide` | command-line tool, interactive mode, MCP and CXXRTL debug servers |

## Contributing

Contributions are welcome. Please open an
[issue](https://github.com/freand76/ferrooxide/issues) to report a bug or to request a
feature; for a bug, a small Verilog/SystemVerilog example that shows it helps a lot.
Pull requests should include a test in `tests/suite/` (see [Testing](#testing)) and keep
`cargo test --release` and `cargo clippy --release --all-targets` clean.

## License

BSD 2-Clause, see [LICENSE](LICENSE).
