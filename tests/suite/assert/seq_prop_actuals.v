// Actual arguments of sequence and property instances that are sequences or edge events
// (IEEE 1800-2017 16.8.2): `s(a ##1 b)`, `p(a, posedge clk)` with `@clk_e` in the body.
module t;
  logic clk = 0, a = 0, b = 0;
  int seen = 0, fails = 0, ok = 1;
  sequence s(x); x; endsequence
  property p(st, clk_e); @clk_e st |=> b; endproperty
  cover property (@(posedge clk) s(a ##1 b)) seen++;
  assert property (p(a, posedge clk)) else fails++;
  always #5 clk = ~clk;
  initial begin
    // ticks at 5, 15, 25, 35: a at 5 and 25, b at 15 only
    a = 1;
    #10 a = 0; b = 1;
    #10 a = 1; b = 0;
    #10 a = 0;
    #10;
    // the sequence matched at 15; a at 25 had no b at 35
    if (seen == 1 && fails == 1) $display("PASSED"); else $display("FAILED %0d %0d", seen, fails);
    $finish;
  end
endmodule
