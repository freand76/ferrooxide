#!/bin/sh
# Simulate the Ibex RISC-V core's simple system (from sv-tests, in ~/projects/sv-tests or
# $SV_TESTS) running its four example programs, and check what each prints.
#
#   tests/ibex.sh [ferrooxide options...]              e.g. --no-jit, --no-fuse, --stats
#   tests/ibex.sh --verilator [ferrooxide options...]  also time Verilator ($VERILATOR,
#                                                       default verilator) on each program
#
# Needs a RISC-V GCC ($RISCV_CC, default riscv64-unknown-elf-gcc) and the core's sources as
# sv-tests' fusesoc build left them (build/lowrisc_ibex_ibex_simple_system_0). Runs the
# RV32IMC configuration (the default `BASE_ISA` is CHERIoT, which the core rejects without
# its writeback stage). Assertion failures are not fatal: the simple system's RAM returns
# its (unknown) last read data with each write response, which the core's X checks report
# until the data port first reads the RAM.
#
# With --verilator each program also runs in ferrooxide and in Verilator from
# tests/ibex_tb.sv with VERILATOR defined, which compiles the core's assertions out: the
# same design in both. Times are wall clock of the run; a Verilator configuration's build
# time is shown once (less on a rebuild with ccache).
set -e
here=$(cd "$(dirname "$0")/.." && pwd)
sv=${SV_TESTS:-$HOME/projects/sv-tests}
cc=${RISCV_CC:-riscv64-unknown-elf-gcc}
bin=${FERROOXIDE:-$here/target/release/ferrooxide}
vl=${VERILATOR:-verilator}
sw=$sv/third_party/cores/ibex/examples/sw/simple_system
compare=0
if [ "$1" = "--verilator" ]; then
    compare=1
    shift
fi
FX_ARGS="$*"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# the arguments tests/svtests.py gives the ibex test (sources, include paths, defines), one
# a line, and the Verilator control files of its file list
python3 - "$here" "$sv" "$work" <<'EOF'
import importlib.util, sys
spec = importlib.util.spec_from_file_location("svtests", sys.argv[1] + "/tests/svtests.py")
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)
job = next(j for j in m.jobs() if j[0] == "generated/fusesoc/ibex-sim.sv")
skip = {"-q", "--elab-only", "-s", "ibex_simple_system", "-DUVM_NO_DPI"}
with open(sys.argv[3] + "/args", "w") as f:
    f.write("\n".join(a for a in job[3][1:] if a not in skip) + "\n")
head = open(sys.argv[2] + "/tests/generated/fusesoc/ibex-sim.sv").read().split("*/")[0]
files = next(l for l in head.splitlines() if l.startswith(":files:")).split()[1:]
with open(sys.argv[3] + "/vlt", "w") as f:
    f.write("\n".join(x for x in files if x.endswith(".vlt")) + "\n")
EOF

# a program: compiled with the simple system's start-up code, as a word-addressed VMEM
build() {
    mkdir -p "$work/$1"
    srcs="$sw/common/simple_system_common.c $sw/$1/$1.c $(ls "$sw/$1"/*.S 2>/dev/null || true)"
    # shellcheck disable=SC2086
    "$cc" -march=rv32imc_zicsr -mabi=ilp32 -static -mcmodel=medany -Os -fvisibility=hidden \
        -nostdlib -nostartfiles -ffreestanding -Wl,--no-warn-rwx-segments -I"$sw/common" \
        -T "$sw/common/link.ld" $srcs "$sw/common/crt0.S" -o "$work/$1/$1.elf"
    "${cc%gcc}objcopy" -O binary "$work/$1/$1.elf" "$work/$1/$1.bin"
    python3 - "$work/$1/$1.bin" "$work/$1/$1.vmem" <<'EOF'
import struct, sys
d = open(sys.argv[1], "rb").read()
d += b"\0" * (-len(d) % 4)
with open(sys.argv[2], "w") as f:
    for i in range(0, len(d), 4):
        f.write("@%08x %08x\n" % (i // 4, struct.unpack("<I", d[i:i + 4])[0]))
EOF
}

# sim <dir> <command...>: run in a directory of its own; sets $t (seconds) and $ok (the
# program printed $want)
sim() {
    d=$1
    shift
    mkdir -p "$d"
    start=$(date +%s.%N)
    (cd "$d" && ulimit -v 4000000 && timeout 1800 "$@" > sim.out 2>&1) || true
    t=$(printf '%.2f' "$(echo "$(date +%s.%N) - $start" | bc)")
    ok=0
    if grep -q "$want" "$d/ibex_simple_system.log" 2>/dev/null; then ok=1; else fail=1; fi
}

# the Verilator binary of a configuration (its -G options), built once; sets $vbin, $vbuild
verilate() {
    key=$(echo "x$*" | tr -c 'a-zA-Z0-9\n' _)
    vbin=$work/vl$key/vtb
    vbuild=""
    [ -x "$vbin" ] && return
    start=$(date +%s.%N)
    # shellcheck disable=SC2046
    "$vl" --binary --timing -O3 --top-module tb -Wno-fatal -Wno-lint -Wno-style \
        -DBASE_ISA=ibex_pkg::BaseIsaRV32I --Mdir "$work/vl$key" -o vtb "$@" \
        $(cat "$work/vlt") $(cat "$work/args") "$here/tests/ibex_tb.sv" > "$work/vl$key.log" 2>&1 ||
        { echo "Verilator build failed:"; tail -5 "$work/vl$key.log"; exit 1; }
    vbuild=" (build $(printf '%.0f' "$(echo "$(date +%s.%N) - $start" | bc)") s)"
    # (the objects and precompiled headers take hundreds of MB)
    find "$work/vl$key" \( -name '*.o' -o -name '*.gch' \) -delete
}

mark() { [ "$ok" = 1 ] && echo ok || echo FAIL; }

fail=0
# run <program> <expected text in its output> [parameters...]
run() {
    prog=$1 want=$2
    shift 2
    build "$prog"
    p=""
    for x in "$@"; do p="$p -Pibex_simple_system.$x"; done
    # shellcheck disable=SC2046,SC2086
    sim "$work/$prog/fx" "$bin" $(cat "$work/args") -DBASE_ISA=ibex_pkg::BaseIsaRV32I \
        -s ibex_simple_system -Pibex_simple_system.SRAMInitFile=\""$work/$prog/$prog.vmem"\" $p $FX_ARGS
    if [ $compare = 0 ]; then
        printf '%-4s  %-18s %7ss\n' "$(mark)" "$prog" "$t"
        [ "$ok" = 1 ] || { tail -5 "$work/$prog/fx/sim.out"; cat "$work/$prog/fx/ibex_simple_system.log" 2>/dev/null || true; }
        return
    fi
    r1="$(mark) $t s"
    p=""
    g=""
    for x in "$@"; do p="$p -Ptb.$x"; g="$g -G$x"; done
    # shellcheck disable=SC2046,SC2086
    sim "$work/$prog/fxv" "$bin" -DVERILATOR $(cat "$work/args") -DBASE_ISA=ibex_pkg::BaseIsaRV32I \
        "$here/tests/ibex_tb.sv" -s tb $p +meminit="$work/$prog/$prog.vmem" $FX_ARGS
    r2="$(mark) $t s"
    # shellcheck disable=SC2086
    verilate $g
    sim "$work/$prog/vl" "$vbin" +meminit="$work/$prog/$prog.vmem"
    r3="$(mark) $t s$vbuild"
    printf '%-18s %-16s %-16s %s\n' "$prog" "$r1" "$r2" "$r3"
}

if [ $compare = 1 ]; then
    "$vl" --version
    printf '%-18s %-16s %-16s %s\n' program ferrooxide "-DVERILATOR" Verilator
fi
run hello_test "^Tick!$"
run pmp_smoke_test "MCAUSE: 0x00000007" PMPEnable=1
run dummy_instr_test "^PASS:" SecureIbex=1
run dit_test "^PASS:" SecureIbex=1
exit $fail
