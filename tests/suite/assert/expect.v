// `expect` (IEEE 1800-2017 16.17): the process waits for the property's one attempt, which
// starts at the next clock tick; then the pass or fail action runs in the process. Without
// a fail action a failure reports an error.
module t;
  reg clk = 0, a = 0, b = 0;
  integer t1 = 0, t2 = 0, t3 = 0, r1 = 0, r2 = 0, r3 = 0;
  always #5 clk = ~clk;
  default clocking @(posedge clk); endclocking
  initial begin
    #2 a = 1;
    #10 a = 0; b = 1;
    #10 b = 0;
  end
  initial begin
    // attempt at 5: a, then b at 15
    e1: expect (@(posedge clk) a ##1 b) r1 = 1; else r1 = 2;
    t1 = $time;
    // attempt at 25: a is 0
    expect (a ##1 b) r2 = 1; else r2 = 2;
    t2 = $time;
    // a vacuous success at 35
    expect (a |-> b) r3 = 1;
    t3 = $time;
    if (r1 == 1 && t1 == 15 && r2 == 2 && t2 == 25 && r3 == 1 && t3 == 35) $display("PASSED");
    else $display("FAILED %0d@%0d %0d@%0d %0d@%0d", r1, t1, r2, t2, r3, t3);
    $finish;
  end
endmodule
