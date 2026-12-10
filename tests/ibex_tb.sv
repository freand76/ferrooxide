// Top level for comparing simulators on the Ibex simple system (tests/ibex.sh --verilator),
// compiled with VERILATOR defined so the system takes its clock and reset from here: the
// same clock as the system makes itself otherwise, and a reset that falls from 1 (the
// core's clock is gated during reset, so its flops reset only on that edge, which a 2-state
// simulator does not see for a variable starting at 0). The program comes from
// +meminit=<vmem>, so one build runs every program.
module tb;
  parameter bit SecureIbex = 1'b0;
  parameter bit PMPEnable = 1'b0;
  logic clk = 1'b0, rst_n = 1'b1;
  string f;
  initial begin
    if ($value$plusargs("meminit=%s", f)) $readmemh(f, u_top.u_ram.u_ram.mem);
    #1 rst_n = 1'b0;
    #7 rst_n = 1'b1;
  end
  always #1 clk = ~clk;
  ibex_simple_system #(.SecureIbex(SecureIbex), .PMPEnable(PMPEnable))
    u_top (.IO_CLK(clk), .IO_RST_N(rst_n));
endmodule
