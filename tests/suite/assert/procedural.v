// A concurrent assertion in an always procedure (IEEE 1800-2017 16.14.6): its clock is
// inferred from the procedure's event control (or written), an attempt starts at each tick
// where the procedure reaches it, on sampled values; the actions run after the procedure.
module t;
  reg clk = 0, en = 0, a = 0, b = 0;
  integer f1 = 0, p1 = 0, tf = 0, tp = 0, f2 = 0, n = 0;
  always #5 clk = ~clk;
  always @(posedge clk) begin
    n = n + 1;
    if (en) chk: assert property (a |=> b) begin p1 = p1 + 1; tp = $time; end else begin f1 = f1 + 1; tf = $time; end
    else assert property (@(posedge clk) !b) else f2 = f2 + 1;
  end
  initial begin
    @(negedge clk) en = 1; a = 1;   // 10: attempt at 15, fails at 25
    @(negedge clk) en = 0;          // 20: none at 25
    @(negedge clk) en = 1;          // 30: attempt at 35
    @(negedge clk) en = 0; b = 1;   // 40: passes at 45; the else branch fails at 45
    @(negedge clk) b = 0;           // 50
    #10;
    if (f1 == 1 && tf == 25 && p1 == 1 && tp == 45 && f2 == 1) $display("PASSED");
    else $display("FAILED f1=%0d@%0d p1=%0d@%0d f2=%0d", f1, tf, p1, tp, f2);
    $finish;
  end
endmodule
