// Subroutine calls in match items (IEEE 1800-2017 16.11): they run each time the sequence
// up to them matches, with the local variables' values, in the tick's time step.
module t;
  reg clk = 0, a = 0, b = 0;
  reg [7:0] v = 0;
  integer seen = 0, starts = 0, t_note = 0, t_start = 0;
  function void note(int x);
    seen = seen * 100 + x;
    t_note = $time;
  endfunction
  function void start();
    starts++;
    t_start = $time;
  endfunction
  always #5 clk = ~clk;
  sequence s;
    int x;
    @(posedge clk) (a, x = v, start()) ##2 (b, note(x));
  endsequence
  assert property (s) else ;
  initial begin
    @(negedge clk) a = 1; v = 7;   // 10: the attempt at 15 starts, b at 35
    @(negedge clk) a = 0; v = 9;   // 20: the attempt at 25 fails
    @(negedge clk) b = 1;          // 30
    @(negedge clk) b = 0;          // 40
    @(negedge clk);
    if (seen == 7 && t_note == 35 && starts == 1 && t_start == 15) $display("PASSED");
    else $display("FAILED %0d@%0d %0d@%0d", seen, t_note, starts, t_start);
    $finish;
  end
endmodule
