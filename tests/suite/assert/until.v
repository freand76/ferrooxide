// `until` and `until_with` of boolean operands (IEEE 1800-2017 16.12.13): `b until c` holds
// while b holds at each tick before c does (none at c's tick), `until_with` also at c's
// tick; both are weak (an attempt still running at the end does not fail).
module t;
  reg clk = 0;
  reg s = 0, b = 0, c = 0;
  integer f1 = 0, f2 = 0, t1 = 0, t2 = 0, n = 0; // n: ticks so far, k + 2 at tick k
  always #5 clk = ~clk;
  always @(posedge clk) n <= n + 1;
  u1: assert property (@(posedge clk) s |-> b until c) else begin f1 = f1 + 1; t1 = t1 * 100 + n; end
  u2: assert property (@(posedge clk) s |-> b until_with c) else begin f2 = f2 + 1; t2 = t2 * 100 + n; end
  task step(input bs, input bb, input bc);
    @(negedge clk) begin s = bs; b = bb; c = bc; end
  endtask
  initial begin
    // tick 0..2: b, then c without b: u1 passes, u2 fails at tick 2
    step(1, 1, 0); step(0, 1, 0); step(0, 0, 1);
    // tick 3: b and c at once: both pass
    step(1, 1, 1);
    // tick 4: neither: both fail
    step(1, 0, 0);
    // tick 5..: b for ever, no c: no failure
    step(1, 1, 0); step(0, 1, 0); step(0, 1, 0); step(0, 1, 0);
    #1;
    if (f1 == 1 && t1 == 6 && f2 == 2 && t2 == 406) $display("PASSED");
    else $display("FAILED f1=%0d t1=%0d f2=%0d t2=%0d", f1, t1, f2, t2);
    $finish;
  end
endmodule
