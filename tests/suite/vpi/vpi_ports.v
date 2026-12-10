// expected
// args: vpi_ports.c
// The ports of instances through VPI (IEEE 1800-2017 37.13): in order, with direction,
// index and size, their values, and the signal inside (vpiLowConn); ANSI and non-ANSI
// ports.
module leaf(input [1:0] i, output o);
  assign o = ^i;
endmodule
module ansi(input [3:0] x, output reg [7:0] y, inout z);
  leaf inner(.i(x[1:0]), .o());
  always @* y = {x, x};
endmodule
module old(p, q);
  input p;
  output [2:0] q;
  assign q = {3{p}};
endmodule
module top;
  wire [7:0] y;
  wire z, p;
  wire [2:0] q;
  ansi a(.x(4'h6), .y(y), .z(z));
  old b(.p(1'b1), .q(q));
  import "DPI-C" context function void probe();
  initial #1 probe();
endmodule
