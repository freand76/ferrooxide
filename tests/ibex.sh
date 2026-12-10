#!/bin/sh
# Simulate the Ibex RISC-V core's simple system (from sv-tests, in ~/projects/sv-tests or
# $SV_TESTS) running its four example programs, and check what each prints.
#
#   tests/ibex.sh [ferrooxide options...]     e.g. --no-jit, --no-fuse, --stats
#
# Needs a RISC-V GCC ($RISCV_CC, default riscv64-unknown-elf-gcc) and the core's sources as
# sv-tests' fusesoc build left them (build/lowrisc_ibex_ibex_simple_system_0). Runs the
# RV32IMC configuration (the default `BASE_ISA` is CHERIoT, which the core rejects without
# its writeback stage). Assertion failures are not fatal: the simple system's RAM returns
# its (unknown) last read data with each write response, which the core's X checks report
# until the data port first reads the RAM.
set -e
here=$(cd "$(dirname "$0")/.." && pwd)
sv=${SV_TESTS:-$HOME/projects/sv-tests}
cc=${RISCV_CC:-riscv64-unknown-elf-gcc}
bin=${FERROOXIDE:-$here/target/release/ferrooxide}
sw=$sv/third_party/cores/ibex/examples/sw/simple_system
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# the command tests/svtests.py runs for the ibex test, as a list of arguments
python3 - "$here" "$bin" > "$work/args" <<'EOF'
import importlib.util, sys
spec = importlib.util.spec_from_file_location("svtests", sys.argv[1] + "/tests/svtests.py")
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)
job = next(j for j in m.jobs() if j[0] == "generated/fusesoc/ibex-sim.sv")
print("\n".join([sys.argv[2]] + [a for a in job[3][1:] if a not in ("-q", "--elab-only")]))
EOF

# a program: compiled with the simple system's start-up code, as a word-addressed VMEM
build() {
    mkdir -p "$work/$1"
    srcs="$sw/common/simple_system_common.c $sw/$1/$1.c $(ls "$sw/$1"/*.S 2>/dev/null || true)"
    # shellcheck disable=SC2086
    "$cc" -march=rv32imc_zicsr -mabi=ilp32 -static -mcmodel=medany -Os -fvisibility=hidden \
        -nostdlib -nostartfiles -ffreestanding -Wl,--no-warn-rwx-segments -I"$sw/common" -T "$sw/common/link.ld" \
        $srcs "$sw/common/crt0.S" -o "$work/$1/$1.elf"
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

fail=0
# run <program> <expected text in its output> [parameters...]
run() {
    prog=$1 want=$2
    shift 2
    build "$prog"
    params=""
    for p in "$@"; do params="$params -Pibex_simple_system.$p"; done
    start=$(date +%s.%N)
    # shellcheck disable=SC2046,SC2086
    (cd "$work/$prog" && ulimit -v 4000000 && timeout 300 $(cat "$work/args" | tr '\n' ' ') \
        -DBASE_ISA=ibex_pkg::BaseIsaRV32I -Pibex_simple_system.SRAMInitFile=\""$work/$prog/$prog.vmem"\" \
        $params $FX_ARGS > "$work/$prog/sim.out" 2>&1) || true
    t=$(echo "$(date +%s.%N) - $start" | bc)
    if grep -q "$want" "$work/$prog/ibex_simple_system.log" 2>/dev/null; then
        printf 'ok    %-18s %5.1fs\n' "$prog" "$t"
    else
        printf 'FAIL  %-18s %5.1fs\n' "$prog" "$t"
        tail -5 "$work/$prog/sim.out"
        cat "$work/$prog/ibex_simple_system.log" 2>/dev/null || true
        fail=1
    fi
}

FX_ARGS="$*"
run hello_test "^Tick!$"
run pmp_smoke_test "MCAUSE: 0x00000007" PMPEnable=1
run dummy_instr_test "^PASS:" SecureIbex=1
run dit_test "^PASS:" SecureIbex=1
exit $fail
