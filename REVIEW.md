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

## Notes for later crates

- `ferrooxide-rt`: duplicated doc line `/// Run until no events remain…`
  (`vm/mod.rs:794-795`).
