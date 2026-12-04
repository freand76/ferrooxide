`timescale 1ns/1ps
module tb;
  real r = 1.5;
  initial begin #10 $display("r=%g", r); $finish; end
  final $display("final block ran");
endmodule
