// Arrays too large for memory are stored sparsely: elements not written read as their
// initial value (x for 4-state, 0 for 2-state), every access of an element works as for
// any array (IEEE 1800-2017 7.4); `'{default: v}` gives every element its initial value.
module top;
  localparam int N = 1 << 24;
  logic [63:0] mem [N];
  bit [31:0] bmem [0:N-1];
  logic [7:0] fill [N] = '{default: 8'h5a};
  logic [63:0] q, comb;
  int addr = 5;
  bit ok = 1;

  always_comb comb = mem[addr];

  task check(input bit c, input string what);
    if (!c) begin
      $display("FAILED %s", what);
      ok = 0;
    end
  endtask

  initial begin
    check(mem[0] === 'x && mem[N - 1] === 'x && bmem[12345] == 0, "initial values");
    check(mem[N] === 'x, "out of range");
    check(fill[N - 2] == 8'h5a, "default initializer");
    fill[1] = 0;
    check(fill[1] == 0 && fill[2] == 8'h5a, "write after default initializer");
    mem[3] = 64'h0123_4567_89ab_cdef;
    mem[N - 1] = 7;
    for (int i = 0; i < N; i += N / 16) bmem[i] = i + 1;
    check(mem[3] == 64'h0123_4567_89ab_cdef && mem[N - 1] == 7 && mem[4] === 'x, "blocking");
    check(bmem[N / 16] == N / 16 + 1 && bmem[N / 16 + 1] == 0, "2-state");
    mem[3][7:0] = 8'hff;
    mem[3][addr*8 +: 8] = 8'h00;
    check(mem[3] == 64'h0123_0067_89ab_cdff, "part selects");
    mem[addr] <= 64'd42;
    #1 check(mem[5] == 42 && comb == 42, "nonblocking and combinational read");
    mem[addr] = 64'd43;
    #1 check(comb == 43, "combinational wake");
    for (int i = 0; i < 1000; i++) mem[i] = 'x;
    check(mem[3] === 'x, "rewritten to x");
    if (ok) $display("PASSED");
  end
endmodule
