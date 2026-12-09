// exit: 1
// A pure imported function has inputs only (IEEE 1800-2017 35.5.2).
module top;
  import "DPI-C" pure function int c_f(input int a, output int b);
endmodule
