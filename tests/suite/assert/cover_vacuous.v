// A cover counts only non-vacuous successes (IEEE 1800-2017 16.14.8): an implication is
// non-vacuous only if its consequent is, `or` if either side is.
module t;
  reg clk = 0, a = 0, b = 0, c = 0;
  integer nested = 0, ored = 0, nested_hit = 0, ored_hit = 0;
  always #5 clk = ~clk;
  cover property (@(posedge clk) a |-> (b |-> c)) nested++;
  cover property (@(posedge clk) (b |-> 1) or (a |-> 1)) ored++;
  initial begin
    a = 1;              // b = 0: the inner implication is vacuous; the or's right side holds
    repeat (3) @(negedge clk);
    nested_hit = nested; ored_hit = ored;
    b = 1; c = 1;       // both non-vacuous
    @(negedge clk);
    if (nested_hit == 0 && ored_hit == 3 && nested == 1 && ored == 4) $display("PASSED");
    else $display("FAILED: nested %0d/%0d or %0d/%0d", nested_hit, nested, ored_hit, ored);
    $finish;
  end
endmodule
