// process::suspend and resume (IEEE 1800-2017 9.7) of a clocked always block, beside
// another one on the same clock: the clock edges while it is suspended are missed, the
// other block keeps counting, and after the resume it counts again from the next edge.
module top;
  reg clk = 0;
  int a, b;
  process pa;
  int errors;

  always #5 clk = ~clk;
  always @(posedge clk) begin
    if (pa == null) pa = process::self();
    a++;
  end
  always @(posedge clk) b++;

  initial begin
    #12;  // edges at 5: a = b = 1
    pa.suspend();
    #20;  // edges at 15, 25
    if (a != 1 || b != 3) begin $display("FAIL suspended: a %0d b %0d", a, b); errors++; end
    pa.resume();
    #20;  // edges at 35, 45
    if (a != 3 || b != 5) begin $display("FAIL resumed: a %0d b %0d", a, b); errors++; end
    if (errors == 0) $display("PASSED");
    $finish;
  end
endmodule
