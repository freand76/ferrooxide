// Procedural concurrent assertions (IEEE 1800-2017 16.14.6): each time the procedure
// reaches one, an attempt is queued with the values its automatic variables (a loop
// variable) have there, also for its action blocks; the attempts a procedure queued in a
// time step are dropped if it runs again in that time step (16.14.6.2).
module t;
  reg clk = 0, x = 0;
  reg [3:0] a = 0, b = 0;
  integer seen = 0, twice = 0, glitch = 0, ok = 0;
  always #5 clk = ~clk;

  always @(posedge clk) begin
    for (int i = 0; i < 4; i++)
      assert property (a[i] |=> b[i]) ok++; else seen = seen * 10 + i;
    repeat (2) assert property (a[3] |-> b[3]) else twice++;
  end

  // queued and dropped in the same time step: no attempt
  always @(x) if (x) assert property (@(posedge clk) 0) else glitch++;

  initial begin
    @(negedge clk) a = 4'b1101; b = 0;   // tick at 15
    @(negedge clk) a = 0; b = 4'b0001;   // tick at 25: bits 2 and 3 fail
    @(negedge clk) a = 0; b = 0;
    #2 x = 1;
    #0 x = 0;   // 32: dropped
    #10 x = 1;
    #1 x = 0;   // 42 then 43: the attempt queued at 42 stays, fails at 45
    #20;
    // ok: 4 attempts at each of the 6 ticks (vacuous passes included), but 2 failures
    if (seen == 23 && twice == 2 && glitch == 1 && ok == 6 * 4 - 2)
      $display("PASSED");
    else $display("FAILED %0d %0d %0d %0d", seen, twice, glitch, ok);
    $finish;
  end
endmodule
