// Properties decided at the tick an attempt starts (IEEE 1800-2017 16.12): passes and
// failures over all values of a, b, c, one combination a tick. A vacuous success runs an
// assertion's pass action, but a cover counts only non-vacuous ones (16.14.8).
module t;
  reg clk = 0, a = 0, b = 0, c = 0;
  integer p[1:10], f[1:10];
  always #5 clk = ~clk;
  initial for (int i = 1; i <= 10; i++) begin p[i] = 0; f[i] = 0; end
  assert property (@(posedge clk) a |-> b) p[1]++; else f[1]++;
  assert property (@(posedge clk) a and b) p[2]++; else f[2]++;
  assert property (@(posedge clk) a or c) p[3]++; else f[3]++;
  assert property (@(posedge clk) if (a) b else c) p[4]++; else f[4]++;
  assert property (@(posedge clk) not (a |-> b)) p[5]++; else f[5]++;
  assert property (@(posedge clk) reject_on(c) (a |-> b)) p[6]++; else f[6]++;
  assert property (@(posedge clk) accept_on(c) b) p[7]++; else f[7]++;
  cover property (@(posedge clk) a |-> b) p[8]++;
  assert property (@(posedge clk) a ##0 b |-> c) p[9]++; else f[9]++;
  cover property (@(posedge clk) accept_on(c) b) p[10]++;
  initial begin
    for (int i = 0; i < 8; i++) begin
      {a, b, c} = i;
      @(negedge clk);
    end
    if (p[1] == 6 && f[1] == 2 && p[2] == 2 && f[2] == 6 && p[3] == 6 && f[3] == 2 &&
        p[4] == 4 && f[4] == 4 && p[5] == 2 && f[5] == 6 && p[6] == 3 && f[6] == 5 &&
        p[7] == 6 && f[7] == 2 && p[8] == 2 && p[9] == 7 && f[9] == 1 && p[10] == 2)
      $display("PASSED");
    else
      for (int i = 1; i <= 10; i++) $display("FAILED: %0d: %0d passes, %0d failures", i, p[i], f[i]);
    $finish;
  end
endmodule
