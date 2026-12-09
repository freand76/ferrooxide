// expected
// accept_on, reject_on and their sync_ forms (IEEE 1800-2017 16.12.14): an attempt ends
// as a success or a failure where the condition holds; the asynchronous forms also when
// it becomes true between the ticks, at once. `case` properties (16.12.16): the first item
// whose label is `===` the expression; none and no default: true.
module t;
  reg clk = 0, go = 0, gc = 0, a = 0, stop = 0, pulse = 0;
  reg [1:0] m = 0;
  always #5 clk = ~clk;

  pl: assert property (@(posedge clk) go |=> a[*3]) else $display("%0t pl failed", $time);
  ac: assert property (@(posedge clk) accept_on (stop) go |=> a[*3]) else $display("%0t ac failed", $time);
  rj: assert property (@(posedge clk) reject_on (stop) go |=> a[*3]) else $display("%0t rj failed", $time);
  aa: assert property (@(posedge clk) accept_on (pulse) go |=> a[*3]) else $display("%0t aa failed", $time);
  sa: assert property (@(posedge clk) sync_accept_on (pulse) go |=> a[*3]) else $display("%0t sa failed", $time);
  ar: assert property (@(posedge clk) reject_on (pulse) go |=> 1[*3]) else $display("%0t ar failed", $time);
  sr: assert property (@(posedge clk) sync_reject_on (pulse) go |=> 1[*3]) else $display("%0t sr failed", $time);

  c1: assert property (@(posedge clk) gc |-> case (m) 2'd0: a; 2'd1, 2'd2: ##1 a; default: 0; endcase)
    else $display("%0t c1 failed", $time);
  c2: assert property (@(posedge clk) gc |-> case (m) 2'd0: a; endcase) else $display("%0t c2 failed", $time);

  // values for tick k (posedge at 10k-5), set before it
  task step(input g, input igc, input [1:0] im, input ia, input is);
    go = g; gc = igc; m = im; a = ia; stop = is;
    @(negedge clk);
  endtask
  initial begin
    step(0, 0, 0, 0, 0);  // 1
    step(1, 1, 1, 0, 0);  // 2
    step(0, 0, 0, 1, 0);  // 3 (pulse at 27)
    step(0, 0, 0, 0, 1);  // 4
    step(0, 0, 0, 1, 0);  // 5
    step(0, 1, 3, 1, 0);  // 6
    step(0, 1, 0, 0, 0);  // 7
    step(0, 1, 2, 0, 0);  // 8
    step(0, 0, 0, 1, 0);  // 9
    step(0, 0, 0, 0, 0);  // 10
    $finish;
  end
  initial begin
    #27 pulse = 1;
    #1 pulse = 0;
  end
endmodule
