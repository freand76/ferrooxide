# ferrooxide

4-state event-driven Verilog/SystemVerilog simulator in Rust, Cranelift JIT.
`target/release/ferrooxide [opts] files... [+plusargs]` parses, elaborates, compiles, simulates.
Behaviour: IEEE 1364-2005 / 1800-2017 (SV rules by default, `-g2005` for Verilog-2005),
measured with sv-tests. Speed: ≥10x Icarus (speed baseline only). Plan/status: `PLAN.md`.

## Layout
- `crates/ferrooxide-front`: preprocessor, lexer, `syntax/` (IEEE 1800 parser; resolves only
  type names), `lower/` (syntax tree -> AST, desugars, names/types as written).
- `crates/ferrooxide-compile`: `lib.rs` (state, scopes, lookup, const eval), `types.rs`,
  `elab/`, codegen (`codegen.rs`, `expr.rs`, `call.rs`, `stmt.rs`, `heap.rs`, `class.rs`,
  `vif.rs`, `unit.rs`), `konst.rs`, `lint.rs`.
- `crates/ferrooxide-rt`: `vm/` (`mod.rs` Sim; `sched`, `exec`, `unit`, `heap`, `systask`,
  `dist`), `fast.rs`, `jit.rs`, `fuse.rs`, `ops.rs`, `fmt.rs`, `vcd.rs`, `history.rs`.
- `crates/ferrooxide`: CLI, `-i` console, `mcp.rs`, `cdsp.rs`. Tests: `tests/suite/<area>/`.

## Commands
```sh
cargo build --release
tests/suite.sh [-v] [files|dirs]     # own suite, all three modes
cargo test --release                 # suite + lint + parser snapshots
FX_BLESS=1 cargo test --release -p ferrooxide-front --test parse   # rewrite snapshots
tests/svtests.py [--baseline] [--filter RE]   # sv-tests vs baseline
tests/parsecheck.py [--baseline]     # parser over sv-tests and corpora
cargo build --profile speed && perf stat -e instructions,cycles target/speed/ferrooxide bench/cpuish.v
```
Debug: `--dump-ast`, `--dump-code`, `--stats`, `--parse-only`, `--elab-only`,
`FX_TRACE=<time>`, `FX_GENSTATS=1`, `FX_MAX_MEM_MB` (2048), `FX_MEM_LIMIT_MB` (4096, 0: none).

## Rules
- Each feature: a small test in `tests/suite/<area>/` named `.v` (`.sv` is skipped),
  passing in default, `--no-jit`, `--no-fuse`; self-checking (`PASSED`) or `// expected`
  with a reviewed `.expected`; `// args: +x=1` for plusargs. Behaviour from the standard,
  never another simulator. Then `tests/svtests.py`: nothing worse than the baseline;
  refresh it with `--baseline` after committing.
- New syntax: own node in `syntax/tree.rs` (no `$__` pseudo calls, no reused nodes) and a
  parser snapshot in `crates/ferrooxide-front/tests/parse/` (review the `.ast` diff).
- Front end resolves no names except type names; the compiler gives names meaning. The
  lowering reports "X is not supported" at its line, never drops a construct silently.
- Every item has a doc comment (`missing_docs` on); `cargo clippy --release --all-targets`
  stays warning-free.
- After scheduler/runtime changes: one instructions check on `bench/` (speed is not the
  focus now).
- Memory (14 GB; OOM kills the session): every ferrooxide/iverilog run outside the scripts
  goes under `(ulimit -v 2000000; timeout 60 ...)`. Long jobs in the background. Don't
  rebuild `target/release` while suite/svtests run. Never wait with `pgrep -f "cargo build"`.
- Unsupported leftovers go to PLAN.md "Unsupported (known)".
- Commit finished, tested steps locally; push only when asked. Message: title ≤50 chars,
  imperative, no period; body wrapped at 70, says what and why, no narrative. Never name
  other simulators or private designs.

## Invariants
- Value = `nw` value words + `nw` unknown words (00=0, 10=1, 01=z, 11=x); bits above width
  are 0. Slots below `Program::scratch_words` are temporaries dead at every suspension
  (`ptmp` lives across waits).
- Where IEEE leaves order open: FIFO between active wakes and the combinational settle,
  newest waiter first (`wseq`), fork branches last to first. Time 0: ranked combinational
  processes start first (an `assign` evaluates, `always @*`/`always_comb` only arm their
  wait), then the rest in `start_order`; `always_comb`/`always_latch` bodies get their
  9.2.2.2.2 run from `Sim::kicks`, queued to Inactive when the first active pass drains.
- Fusion only for pure combinational processes with blocking writes to outputs nothing
  else writes.
- Stores to forced signals take the generic path (`SignalInfo::forced` in `fast::lower`).
- JIT reads `ProcRt` (pc@0, wait@4, wseq@8) and `Hot` offsets directly: keep `jit.rs` in sync.
