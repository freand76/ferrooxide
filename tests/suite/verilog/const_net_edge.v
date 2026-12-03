// expected
// A net with a constant driver changes from z at time 0, when its continuous assignment is
// evaluated: an edge for processes waiting at time 0.
module top;
  wire c = 1'b1;
  wire d;
  assign d = 1'b0;
  always @(posedge c) $display("posedge c");
  always @(negedge d) $display("negedge d");
endmodule
