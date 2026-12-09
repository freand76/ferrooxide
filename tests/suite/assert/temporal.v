// expected
// nexttime, always, eventually, until and their strong forms, strong and weak sequences,
// followed-by (IEEE 1800-2017 16.12.2, 16.12.9-13). When simulation ends, an attempt still
// running fails if it waits for a strong sequence, or for a weak one under `not`; a weak
// one holds. A consequent of `|=>` after the last tick never starts.
module t;
  reg clk = 0, go = 0, a = 0, b = 0;
  always #5 clk = ~clk;

  // weak: a next tick that never comes is fine
  n1: assert property (@(posedge clk) go |-> nexttime a) else $display("%0t n1 failed", $time);
  n2: assert property (@(posedge clk) go |-> s_nexttime a) else $display("%0t n2 failed", $time);
  n3: assert property (@(posedge clk) go |-> nexttime [2] a) else $display("%0t n3 failed", $time);
  al: assert property (@(posedge clk) go |=> always [0:2] a) else $display("%0t al failed", $time);
  sa: assert property (@(posedge clk) go |-> s_always [3:4] a) else $display("%0t sa failed", $time);
  ev: assert property (@(posedge clk) go |-> s_eventually b) else $display("%0t ev failed", $time);
  e2: assert property (@(posedge clk) go |-> eventually [1:2] b) else $display("%0t e2 failed", $time);
  un: assert property (@(posedge clk) go |=> (a s_until b)) else $display("%0t un failed", $time);
  uw: assert property (@(posedge clk) go |=> (a until b)) else $display("%0t uw failed", $time);
  u3: assert property (@(posedge clk) go |-> (a s_until b)) else $display("%0t u3 failed", $time);
  u4: assert property (@(posedge clk) go |-> (a until b)) else $display("%0t u4 failed", $time);
  st: assert property (@(posedge clk) go |-> strong(##[1:$] b)) else $display("%0t st failed", $time);
  wk: assert property (@(posedge clk) go |-> weak(##[1:$] b)) else $display("%0t wk failed", $time);
  nt: assert property (@(posedge clk) go |-> not (##[1:$] b)) else $display("%0t nt failed", $time);
  fo: assert property (@(posedge clk) go |-> (1 #=# a)) else $display("%0t fo failed", $time);
  fc: cover property (@(posedge clk) go #=# (a or b)) $display("%0t fc covered", $time);

  // values for tick k (posedge at 10k-5), set before it
  task step(input g, input ia, input ib);
    go = g; a = ia; b = ib;
    @(negedge clk);
  endtask
  initial begin
    step(0, 0, 0);  // 1
    step(1, 0, 0);  // 2
    step(0, 1, 0);  // 3
    step(0, 0, 0);  // 4
    step(0, 1, 0);  // 5
    step(0, 1, 1);  // 6
    step(0, 1, 0);  // 7
    step(1, 1, 0);  // 8: no tick after it
    $finish;
  end
endmodule
