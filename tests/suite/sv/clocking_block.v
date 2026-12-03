// expected
// Clocking blocks (IEEE 1800-2017 14): inputs sampled at the clocking event (#1step: the
// value before the time step, #3: three units before), outputs driven at the event plus the
// output skew (14.16: in the time step of an event at once, else at the next event; `##n`
// counts events), `##n` waiting for events of the default clocking block (14.11: `##0`
// outside the time step of an event waits for the next one).
`timescale 1ns/1ns
module t;
  logic clk = 0;
  always #5 clk = ~clk;
  logic [7:0] a = 0, b = 0, c = 0;
  clocking cb @(posedge clk);
    default input #1step output #2;
    input a;
    input #3 d = c;
    output b;
    inout c;
  endclocking
  default clocking cb;
  initial begin
    #5 a = 1;          // same step as the edge at 5: sampled 0 there
    #8 c = 7;          // at 13: the edge at 15 samples c at 12 (#3): 0; at 25: 7
  end
  initial begin
    @(cb);
    $display("%0t a=%0d d=%0d", $time, cb.a, cb.d);
    cb.b <= 8'h11;     // at 5 + 2
    #2 $display("%0t b=%h", $time, b);
    #1 $display("%0t b=%h", $time, b);
    ##1;
    $display("%0t a=%0d d=%0d c=%0d", $time, cb.a, cb.d, cb.c);
    cb.b <= ##2 8'h22;  // two events on: at 35 + 2
    ##1;
    $display("%0t a=%0d d=%0d c=%0d b=%h", $time, cb.a, cb.d, cb.c, b);
    #3 cb.c <= 9;       // between events (at 28): at the next one, 35 + 2
    @(cb);
    $display("%0t b=%h c=%0d", $time, b, c);
    #3 $display("%0t b=%h c=%0d", $time, b, c);
    ##0 $display("%0t ##0", $time);
    #1 ##0 $display("%0t ##0 later", $time);
    $finish;
  end
endmodule
