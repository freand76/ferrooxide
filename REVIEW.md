# Code review findings

The crates are reviewed one at a time. Each finding gives its place, what goes wrong and how it
was seen; "reproduced" means a small design showed it.

## crates/ferrooxide (CLI, console, MCP, CDSP)

### Bugs

1. **`--cdsp -i`: `$finish` reached from the console skips the final blocks and the VCD end**
   (reproduced). `cdsp.rs:457` `console()` marks the simulation finished but never calls
   `sim.finish()`; `quit` (`cdsp.rs:603`) and end of input (`cdsp.rs:584`) then skip
   `finish()` because the status is already `Finished`. `run` then `quit` prints the final
   block's `$display` with `-i` but not with `--cdsp 0 -i`. Root: `Sim::finish` is not
   idempotent (it runs the final blocks on every call). Fix: `Session::finish` runs them once
   (a flag); cdsp calls `ses.finish()` instead of `sim.finish()` (`cdsp.rs:129`, `:437`) and
   always on quit.

2. **`set`/`force` on a `real` stores integer bits** (reproduced). `set r 1` gives
   `r = 4.94066e-324`. `session.rs:476` `parse_value` does not know reals (while
   `format_signal` does). Fix: parse a real and store its bit pattern.

3. **`parse_value` ignores the size of a sized number** (reproduced). `set v 4'bx` on an
   8-bit `v` gives `xxxxxxxx`; IEEE 1800 5.7.1: 4 bits of x, zero-extended (`0000xxxx`). The
   x/z extension (`session.rs:558`) should stop at the given size; only unsized numbers
   (`'bx`, `'z`) fill the width. Also: a leading `-` before a sized number (`-8'd5`) is
   dropped, and an empty digit string (`8'h`) is accepted as 0.

### Smaller issues

- `-pfileline=1` is lost on `restart` and in `--mcp`: `LoadOptions` has no field for it and
  `session::load` never calls `set_fileline`.
- `restart` with `--cdsp -i` drops watches and breakpoints (`cdsp.rs:138` builds a fresh
  `Session`); plain `-i` keeps them by name.
- `--cdsp` always exits with status 0, even after `$fatal` (the other modes check
  `sim.fatal`).
- `--max-time` is ignored with `-i` and `--cdsp`, without a warning.
- A bad `--max-time` value (`--max-time abc`) exits with status 2 and no message.
- `Session::status` prints the time twice: `time 100 (100 units of 1ns)` (`session.rs:204`).

### Looked at, fine

The MCP server (JSON-RPC handling, output capture, notifications) and the console (line
editor, terminal restore, prompt handshake with the CDSP thread). The runtime writes only to
its output stream or stderr, so nothing breaks the MCP protocol on stdout.

## crates/ferrooxide-rt (runtime)

Read in full: `vm/dist.rs`, `history.rs`, `fuse.rs`, `vm/unit.rs`, `vcd.rs`, `assert.rs`,
`fmt.rs`, `fast.rs` (lowering and kernels), `vm/sched.rs`, `vm/mod.rs`, `vm/exec.rs`; the
display, file and `$readmem`/`$writemem` parts of `vm/systask.rs`; the arithmetic, shift, power
and mux parts of `ops.rs`; the queue operations of `vm/heap.rs`. Not read line by line: `jit.rs`
(the suite already runs every test with and without the JIT), the scan functions of
`vm/systask.rs`, the associative-array and class parts of `vm/heap.rs`, and the type
definitions in `lib.rs`.

### Bugs

1. **Inertial updates of parts of different array elements cancel each other** (reproduced).
   `vm/sched.rs:816`: the pending-update key is `(sig, lsb)`; for `Res::ElemBits` it leaves
   out the element, and `Res::Elem(e)` puts `e` where `lsb` goes. With
   `assign #2 w[1][3:0] = a; assign #2 w[2][3:0] = b;` and `a`, `b` changing in the same
   step, `w[1][3:0]` never takes its value (`w1=0`, should be 5); every mode gives the same
   result. Fix: key on (signal, element, lsb).

2. **`disable fork` / `disable` of a block does not end the processes it stops as killed**
   (reproduced). `vm/exec.rs:382` (and the named-block loop below it) sets `done` and bumps
   `gen` without `proc_end`, unlike `ProcOp::Kill`. So `p.await()` on such a process never
   returns, and `p.status()` says `FINISHED` (it sees only the new `gen`) where IEEE
   1800-2017 9.7 says `KILLED`. Fix: call `proc_end(c, 4)` for each process stopped, as
   `Kill` does.

3. **`cover property` counts a vacuous nested implication as a hit** (reproduced).
   `assert.rs:259/275`: the outcome of the consequent is dropped (`Pass { .. } => {}`), so
   `a |-> (b |-> c)` with `a=1, b=0` is reported non-vacuous; IEEE 1800-2017 16.14.8: an
   implication is non-vacuous only if the consequent's attempt is. `cover property
   (@(posedge clk) a |-> (b |-> c))` fires on every clock.

4. **`or` takes the first pass, vacuous or not** (reproduced). `assert.rs:227`: with
   `(b |-> 1) or (a |-> 1)`, `a=1, b=0`, both sides pass in the same tick and the vacuous
   left one is taken, so the cover never fires; 16.14.8: `or` is non-vacuous if either side
   passes non-vacuously. Fix: prefer a non-vacuous pass (and wait for a still-running side
   when the decided one is vacuous).

5. **`%05d` of a negative number puts the zeros before the sign** (reproduced). `fmt.rs:525`
   prints `000-5`; zero padding goes after the sign (`-0005`).

6. **`%l` takes an argument** (reproduced). `$display("[%l] [%d]", 7)` prints
   `[          7] []`: `%l`/`%L` (library binding, IEEE 1800-2017 21.2.1.1) takes no argument,
   like `%m`. `fmt.rs:367` handles only `%m`; an unknown letter also takes one silently.

### Smaller issues

- `$writememh`/`$writememb` always write the address comment `// 0x00000000`, whatever the
  start address (`vm/systask.rs:703`).
- `$readmemh`/`$readmemb`: a bad digit reads as 0 and a bad `@address` is ignored, without
  a warning (`vm/systask.rs:669`, `:649`).
- `$fopen` with `"r+"`/`"w+"`/`"a+"` opens the file in one direction only: `r+` cannot be
  written, `w+` cannot be read (`vm/systask.rs:222`).
- `**` uses only the low 64 bits of a wider exponent, and a negative signed exponent wider
  than 64 bits is not noticed (`ops.rs:838`, `:809`).
- `proc_ends` (`vm/mod.rs:304`) gains an entry for every process that ends once any
  `std::process` operation has run, and none is ever removed: it grows without limit in a
  test that forks in a loop.
- `History::record` can stop in the middle of a time step when the budget runs out, so the
  last step recorded may be incomplete (`history.rs:84`).
- `fmt_char` (`%c`) takes x/z bits as their value bit (`fmt.rs:278`); `%s` takes them as
  0.

### Cleanup left by the split into modules (`0939a0a`)

- `vm/mod.rs:794-795`: duplicated doc line `/// Run until no events remain…`.
- `vm/mod.rs`: `/// Convert a plusarg value for $value$plusargs.` sits above
  `enum FileH`'s own doc line (the function went to `systask.rs`).
- `vm/mod.rs`: `#[cfg(feature = "jit")]` twice on `cb_delay`.
- `vm/mod.rs`: runs of up to eight blank lines where code was moved out; misindented lines
  in `eval_const` (`Ones`, `CountBits`) and in the `writers` map in `Sim::new`.

### Against the "behaviour from the standard" rule

25 comments give another simulator (by name or as "the reference") as the source of a
behaviour, e.g. `fmt.rs:1` ("compatible with Icarus Verilog output"), `vm/dist.rs:117`
("as Icarus computes them"), `vm/exec.rs:298`, `vm/sched.rs:460`, `vcd.rs:3`.
`grep -rn "Icarus\|DigSim\|the reference" crates/ferrooxide-rt/src` lists them. Where IEEE
leaves the choice open, the comment can say so and give the rule (as CLAUDE.md's
invariants do).

### Looked at, fine

- `$dist_*`, `$random`, `uniform`: match the standard's C code line for line.
- Edge detection (Table 9-2), `edge_fires`; the 4-state kernels (`and1`, `or1`,
  `resolve1`) and the interpreter's single-word ops (x propagation, shifts by x or ≥ width,
  `==` with x, `?:` with an unknown condition); `ops::binop` division by zero and signed
  division; the arithmetic shift of x/z.
- The NBA queue, forces and releases (`force_mask`, `driven_shadow`, `kick`), fusion
  (`fuse.rs`), combinational ranks and edge groups.
- VCD output, including events triggered repeatedly (checked).
- Queue operations: out-of-range reads give the default, bounded queues, slices.
