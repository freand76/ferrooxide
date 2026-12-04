// A named sequence or property with its own clock inside an assertion of the same clock
// (IEEE 1800-2017 16.13: single-clocked), also when that clock is the default clocking's.
module t;
  reg clk = 0, a = 0, b = 0, en = 1;
  integer f1 = 0, f2 = 0, f3 = 0, t1 = 0;
  always #5 clk = ~clk;
  default clocking @(posedge clk); endclocking
  sequence ab;
    @(posedge clk) a ##1 b;
  endsequence
  property ab_p;
    @(posedge clk) a |=> b;
  endproperty
  c1: assert property (@(posedge clk) a |-> (en throughout ab)) else begin f1++; t1 = $time; end
  c2: assert property (ab_p) else f2++;
  c3: assert property (a |-> ab) else f3++;
  initial begin
    @(negedge clk) a = 1;          // 10: tick 15 a; b at 25
    @(negedge clk) a = 0; b = 1;   // 20
    @(negedge clk) b = 0; a = 1;   // 30: tick 35 a; b missing at 45
    @(negedge clk) a = 0; en = 0;  // 40
    @(negedge clk);
    if (f1 == 1 && t1 == 45 && f2 == 1 && f3 == 1) $display("PASSED");
    else $display("FAILED %0d@%0d %0d %0d", f1, t1, f2, f3);
    $finish;
  end
endmodule
