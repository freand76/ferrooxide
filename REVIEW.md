# Code review findings

The crates are reviewed one at a time. Each finding gives its place, what goes wrong and how it
was seen; "reproduced" means a small design showed it.

## crates/ferrooxide (CLI, console, MCP, CDSP)

### Bugs

1. **Fixed (`83424de`): `--cdsp -i`: `$finish` reached from the console skips the final blocks and the VCD end**
   (reproduced). `cdsp.rs:457` `console()` marks the simulation finished but never calls
   `sim.finish()`; `quit` (`cdsp.rs:603`) and end of input (`cdsp.rs:584`) then skip
   `finish()` because the status is already `Finished`. `run` then `quit` prints the final
   block's `$display` with `-i` but not with `--cdsp 0 -i`. Root: `Sim::finish` is not
   idempotent (it runs the final blocks on every call). Fix: `Session::finish` runs them once
   (a flag); cdsp calls `ses.finish()` instead of `sim.finish()` (`cdsp.rs:129`, `:437`) and
   always on quit.

2. **Fixed (`83424de`): `set`/`force` on a `real` stores integer bits** (reproduced). `set r 1` gives
   `r = 4.94066e-324`. `session.rs:476` `parse_value` does not know reals (while
   `format_signal` does). Fix: parse a real and store its bit pattern.

3. **Fixed (`83424de`): `parse_value` ignores the size of a sized number** (reproduced). `set v 4'bx` on an
   8-bit `v` gives `xxxxxxxx`; IEEE 1800 5.7.1: 4 bits of x, zero-extended (`0000xxxx`). The
   x/z extension (`session.rs:558`) should stop at the given size; only unsized numbers
   (`'bx`, `'z`) fill the width. Also: a leading `-` before a sized number (`-8'd5`) is
   dropped, and an empty digit string (`8'h`) is accepted as 0.

### Smaller issues

- Fixed: `-pfileline=1` is lost on `restart` and in `--mcp`: `LoadOptions` has no field for it and
  `session::load` never calls `set_fileline`.
- Fixed: `restart` with `--cdsp -i` drops watches and breakpoints (`cdsp.rs:138` builds a fresh
  `Session`); plain `-i` keeps them by name.
- Fixed: `--cdsp` always exits with status 0, even after `$fatal` (the other modes check
  `sim.fatal`).
- Fixed: `--max-time` is ignored with `-i` and `--cdsp`, without a warning.
- Fixed: A bad `--max-time` value (`--max-time abc`) exits with status 2 and no message.
- Fixed: `Session::status` prints the time twice: `time 100 (100 units of 1ns)` (`session.rs:204`).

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

1. **Fixed (`5d65f34`): Inertial updates of parts of different array elements cancel each other** (reproduced).
   `vm/sched.rs:816`: the pending-update key is `(sig, lsb)`; for `Res::ElemBits` it leaves
   out the element, and `Res::Elem(e)` puts `e` where `lsb` goes. With
   `assign #2 w[1][3:0] = a; assign #2 w[2][3:0] = b;` and `a`, `b` changing in the same
   step, `w[1][3:0]` never takes its value (`w1=0`, should be 5); every mode gives the same
   result. Fix: key on (signal, element, lsb).

2. **Fixed (`72841f6`): `disable fork` / `disable` of a block does not end the processes it stops as killed**
   (reproduced). `vm/exec.rs:382` (and the named-block loop below it) sets `done` and bumps
   `gen` without `proc_end`, unlike `ProcOp::Kill`. So `p.await()` on such a process never
   returns, and `p.status()` says `FINISHED` (it sees only the new `gen`) where IEEE
   1800-2017 9.7 says `KILLED`. Fix: call `proc_end(c, 4)` for each process stopped, as
   `Kill` does.

3. **Fixed (`0594160`): `cover property` counts a vacuous nested implication as a hit** (reproduced).
   `assert.rs:259/275`: the outcome of the consequent is dropped (`Pass { .. } => {}`), so
   `a |-> (b |-> c)` with `a=1, b=0` is reported non-vacuous; IEEE 1800-2017 16.14.8: an
   implication is non-vacuous only if the consequent's attempt is. `cover property
   (@(posedge clk) a |-> (b |-> c))` fires on every clock.

4. **Fixed (`0594160`): `or` takes the first pass, vacuous or not** (reproduced). `assert.rs:227`: with
   `(b |-> 1) or (a |-> 1)`, `a=1, b=0`, both sides pass in the same tick and the vacuous
   left one is taken, so the cover never fires; 16.14.8: `or` is non-vacuous if either side
   passes non-vacuously. Fix: prefer a non-vacuous pass (and wait for a still-running side
   when the decided one is vacuous).

5. **Fixed (`aa7b698`): `%05d` of a negative number puts the zeros before the sign** (reproduced). `fmt.rs:525`
   prints `000-5`; zero padding goes after the sign (`-0005`).

6. **Fixed (`aa7b698`): `%l` takes an argument** (reproduced). `$display("[%l] [%d]", 7)` prints
   `[          7] []`: `%l`/`%L` (library binding, IEEE 1800-2017 21.2.1.1) takes no argument,
   like `%m`. `fmt.rs:367` handles only `%m`; an unknown letter also takes one silently. (Unknown
   letters: now printed as written, taking no argument, with a compile-time warning.)

### Smaller issues

- Fixed: `$writememh`/`$writememb` always write the address comment `// 0x00000000`, whatever the
  start address (`vm/systask.rs:703`).
- Fixed: `$readmemh`/`$readmemb`: a bad digit reads as 0 and a bad `@address` is ignored, without
  a warning (`vm/systask.rs:669`, `:649`).
- Fixed: `$fopen` with `"r+"`/`"w+"`/`"a+"` opens the file in one direction only: `r+` cannot be
  written, `w+` cannot be read (`vm/systask.rs:222`). (Found while fixing it: `$fgets` into a
  `string` left it empty; fixed too.)
- Fixed: `**` uses only the low 64 bits of a wider exponent, and a negative signed exponent wider
  than 64 bits is not noticed (`ops.rs:838`, `:809`).
- Fixed: `proc_ends` (`vm/mod.rs:304`) gains an entry for every process that ends once any
  `std::process` operation has run, and none is ever removed: it grows without limit in a
  test that forks in a loop.
- Fixed: `History::record` can stop in the middle of a time step when the budget runs out, so the
  last step recorded may be incomplete (`history.rs:84`).
- Fixed: `fmt_char` (`%c`) takes x/z bits as their value bit (`fmt.rs:278`); `%s` takes them as
  0.

### Cleanup left by the split into modules (`0939a0a`)

- Fixed: `vm/mod.rs:794-795`: duplicated doc line `/// Run until no events remain…`.
- Fixed: `vm/mod.rs`: `/// Convert a plusarg value for $value$plusargs.` sits above
  `enum FileH`'s own doc line (the function went to `systask.rs`).
- Fixed: `vm/mod.rs`: `#[cfg(feature = "jit")]` twice on `cb_delay`.
- Fixed: `vm/mod.rs`: runs of up to eight blank lines where code was moved out; misindented lines
  in `eval_const` (`Ones`, `CountBits`) and in the `writers` map in `Sim::new`.

### Against the "behaviour from the standard" rule

25 comments give another simulator (by name or as "the reference") as the source of a
behaviour, e.g. `fmt.rs:1` ("compatible with Icarus Verilog output"), `vm/dist.rs:117`
("as Icarus computes them"), `vm/exec.rs:298`, `vm/sched.rs:460`, `vcd.rs:3`.
`grep -rn "Icarus\|DigSim\|the reference" crates/ferrooxide-rt/src` lists them. Where IEEE
leaves the choice open, the comment can say so and give the rule (as CLAUDE.md's
invariants do).

Fixed: the comments now give the rule, or the standard's clause and that it leaves the choice
open.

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

## crates/ferrooxide-compile (elaboration and code generation)

26,000 lines: not read in full. Read: `lint.rs`, `konst.rs`, the defparam and elaboration
driver (`lib.rs:758-815`, `elab/params.rs:98-165`), casts and typed patterns
(`resolve.rs:807-845`, `types.rs:1270-1300`), block declarations (`stmt.rs:637-860`). The
rest was exercised with small programs written against the standard (about 200 checks):
expression width and sign rules, operators with x/z, reals, parameters and overrides,
generate, hierarchical names, functions and tasks, `case`/`casez`/`casex`, loops,
`disable`, part-selects, nets and strengths, delays, NBAs, fork/join, events, structs,
unions, enums, queues, dynamic and associative arrays, strings, classes, randomization,
interfaces, packages, `bind`, assertions with local variables. All of those passed in every
mode except the cases below.

### Bugs

1. **Fixed (`2e4e189`): An unpacked array declared in a `begin ... end` block gets a wrong initial value**
   (reproduced, silent). `initial begin int arr[3] = '{1,2,3}; ... end` gives
   `arr = 5, 0, 0`: the low bits of the elements (1, 0, 1) packed into element 0. The same
   with `automatic` and with `byte`. `stmt.rs:805` stores the initializer as one vector
   into `Target::Whole` of an array signal; the static path (`decl_init`) handles arrays.
   In an automatic task body the same declaration is right.

2. **Fixed (`2e4e189`): Unpacked arrays declared in a procedural block cannot be used as a whole**
   (reproduced). For `begin : nb int arr[3]; arr = '{1,2,3}; ... end`, `$display("%p",
   arr)` fails with "array 't.nb.arr' used without index", `arr.sum()` with "unknown
   function 'arr.sum'", and `arr.sum() with (...)` with "not supported for this array".
   The same declarations at module level work. A 2-D one with an initializer
   (`automatic int a[2][2] = '{'{1,2},'{3,4}};`) fails with "an assignment pattern needs a
   known target type here". None of this is in PLAN.md "Unsupported (known)". (Left:
   `%p` of a multi-dimensional array, which fails at module level too; now in PLAN.md.)

3. **Fixed (`01c292d`): Typed assignment patterns of unpacked array types are wrong** (reproduced).
   `typedef int qi_t[$]; a = qi_t'{5,6};` gives `'{1, 0}` (each element cut to one bit);
   the same for a dynamic array type and a `byte` queue type; `typedef int fa_t[3];
   c = fa_t'{5,6,7};` is rejected ("assigned from something that is not an array of the
   same shape"). An untyped `a = '{5,6}` is right. Cause: `type_cast` (`resolve.rs:818`)
   turns every cast other than to string or real into a `SizeCast` to the element's packed
   width, also for types with unpacked or queue dimensions.

4. **Fixed (`01c292d`): A typed pattern as an operand is rejected** (reproduced). `if (q == qi_t'{1,2})`
   fails with "expected a queue or dynamic array value"; comparing with a variable of the
   same type works. Probably the same root as 3.

5. **Fixed (`800056c`): A `defparam` in a top-level module breaks its constant functions** (reproduced).
   With `defparam u3.W = 3;` in module `t` (a top), `localparam integer P = fact(5);`
   fails with "unknown function 'fact'". The early pass for defparams of top modules
   (`lib.rs:775`) calls `eval_params` in a scratch scope where the module's functions are
   not declared yet. The same module below the top works.

### Smaller issues

- Fixed: `$unit::name` is rejected ("this scoped name is not supported", IEEE 1800-2017 3.12.1),
  correctly reported but missing from PLAN.md "Unsupported (known)". (Now listed there.)
- Fixed: Lint: a variable the block writes is never counted as an input, also when it is read
  before it is written (`always @(a) begin y = b; b = a; end` gives no finding for `b`)
  (`lint.rs:36-41`).
- Fixed: `Const::to_i64` (`konst.rs:76`) says it saturates at the bounds of i64; it takes the
  low word (a 65-bit `2**64` gives 0, a 64-bit value ≥ 2**63 a negative number). Wide
  constants in generate conditions and comparisons are right (checked), so the callers
  seem to avoid it there.

### Looked at, fine

`Const` parsing and extension of based, decimal and x/z literals (IEEE 1800-2017 5.7.1);
lint output; defparam registration below the top; everything listed in the first
paragraph. The only failures in those programs not listed here were errors in my
expectations (checked against the standard: `?:` of a signed and an unsigned operand,
`'sb1`, shift precedence, a parameter without a range taking the override's width, plain
names not searching up the instance tree, the time-0 order of `always_comb` against an
initial block's `#0`, which IEEE leaves open).

## crates/ferrooxide-front (preprocessor, lexer, parser, lowering)

Read in full: `preproc.rs`, `lexer.rs`; the places in `lower/` that skip constructs
(`ignored`, `dropped`). The parser and lowering were exercised with small programs (macros,
directives, literals, strings, operator precedence and associativity, `inside`, `==?`,
`->`, attributes, gate and net delays, event lists, `timeunit` against `` `timescale ``).
Not read line by line: `syntax/parse/*`, `lower/*` (the parser snapshots in
`tests/parse/` and `tests/parsecheck.py` cover them).

### Bugs

1. **Fixed (`2627727`): Macro arguments are substituted inside string literals of the macro text**
   (reproduced). `` `define M(x) $display("x=%0d", x); `` with `` `M(7) `` prints `7=7`;
   IEEE 1800-2017 22.5.1: formal arguments are not replaced inside string literals (only
   inside `` `" ... `" ``). `substitute_params` (`preproc.rs:675`) replaces every matching
   word and does not skip `"..."`.

2. **Fixed (`2627727`): Non-ASCII characters in string literals are encoded twice** (reproduced).
   `$display("héllo")` prints `hÃ©llo` (bytes `c3 83 c2 a9`), and `$bits("é")` is 32
   instead of 16. The lexer (`lexer.rs:216`) pushes each UTF-8 byte of the string as a
   `char` of that code, which becomes two bytes again when written out. (PLAN.md lists only
   non-UTF-8 bytes printing as U+FFFD.)

3. **Fixed (`2627727`): A macro continued with `\` does not continue in a file with CRLF line endings**
   (reproduced). `` `define LONG(a) \ `` followed by `\r\n` ends the macro at the line
   end, and the next line is parsed as code ("expected '=' or '<='"). The `\`-newline
   test (`preproc.rs:301`) looks only for `\n` right after the backslash.

4. **Fixed (`2627727`): A comment in a macro argument is part of the argument** (reproduced).
   `` `M(1 /* , */ ) `` fails with "macro `M takes 1 arguments, given 2": the argument
   scan (`preproc.rs:524-566`) runs over the raw text and splits at the comma inside the
   comment. (Also "1 arguments".)

### Smaller issues

- Fixed: `` `elsif `` after `` `else `` is accepted without a message (`preproc.rs:227`); it then
  only turns the rest of the block off.
- Fixed: `` `timescale 1ns/10ns `` (precision coarser than the unit) is accepted and the precision
  set to the unit (`preproc.rs:733`, `p.min(u)`); IEEE 1800-2017 22.7 requires the
  precision to be at least as fine as the unit.
- Fixed: A `\` before a newline inside a string literal is skipped with the newline, so that
  newline is not counted (`preproc.rs:193`): later line numbers in messages are off by one.
- Fixed: A size of 0 (`0'h5`) is accepted and taken as 1 bit (`lexer.rs:327`,
  `konst.rs`); 5.7.1 does not allow a size of zero.
- Fixed: A part-select of a concatenation (`{a, b}[3:0]`) is accepted. (SystemVerilog allows
  it, IEEE 1800-2017 A.8.4; now rejected with `-g2005` only.)

### Looked at, fine

Macros with defaults, empty arguments taking defaults, `` ` `` `` `` pasting, `` `" ``
and `` `\`" ``, `__LINE__` in a macro, escaped identifiers (also as macro names),
`` `include `` with a macro file name, `` `line ``, `` `undefineall ``, nested and
unterminated `` `ifdef ``; number literals with spaces after the size and the base, `?`
digits, fill literals, time literals, real literals; string escapes (`\x`, octal, `\`
newline); attributes against `@(*)`; precedence and associativity of `**` and `?:`;
module `timeunit` over `` `timescale ``.

## Second pass: code the first pass did not read

Covered: the scan functions of `vm/systask.rs` (read in full, and about 20 `$sscanf` /
`$fscanf` checks), the associative-array and class parts of `vm/heap.rs` (checked with
programs against IEEE 1800-2017 7.8, 7.9 and chapter 8), and `jit.rs` with the interpreter,
fusion and the constant evaluator by differential testing: 100 random designs of mixed
width, sign and x/z expressions (all binary, unary, conditional, concatenation, select and
cast operators), run with and without the JIT and fusion (all agreed), and the same
expressions over parameters and over variables in one assignment context (all agreed).

### Bugs

1. Fixed (`e7b6c2c`): **`$fscanf`/`$sscanf` return 0 instead of EOF when the input ends
   after white space** (reproduced). A read loop `while ($fscanf(fd, "%d", x) != -1)` on a
   file ending in a newline never ended; IEEE 1800-2017 21.3.4.3: "If the input ends
   before the first matching failure or conversion, EOF is returned." The suite's
   `verilog/fileread.expected` had the wrong value.

2. Fixed (`fc7aca0`): **A read of a missing associative array entry gives no warning**
   (reproduced); 7.8.6 requires one (not with a default of the array's own, 7.9.11).

3. Fixed (`fec95d5`): **An unknown format letter takes an argument** (the rest of bug 6 of
   the runtime).

### Open questions (not changed)

- **Null handle access is silent**: `h.x` reads 0, `h.x = 5` is dropped, a virtual call on
  null returns 0. IEEE 1800-2017 8.4 makes such an access illegal with an indeterminate
  result, so this is allowed, but a run-time error would find testbench bugs.
- **A typed parameter's initializer is sized on its own**: `localparam [7:0] P = 4'hF +
  4'h1` is 0, while the same expression assigned to an 8-bit variable is 8'h10. The
  standard does not say whether a parameter initialization is an assignment context
  (6.20.2, 11.6); committee discussions lean towards treating it as one. Random tests show
  many such differences, all of this one kind.

### Still not read line by line

The parser and lowering (`syntax/parse/*`, `lower/*`: covered by the parser snapshots and
`tests/parsecheck.py`) and most of the compiler.

