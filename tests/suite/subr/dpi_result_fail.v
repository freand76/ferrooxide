// exit: 1
// An imported function's result is a small value: void, byte, shortint, int, longint,
// real, shortreal, chandle, string or a scalar bit or logic (IEEE 1800-2017 35.5.5).
module top;
  import "DPI-C" function bit [7:0] c_vec(input int a);
  initial $display("%0d", c_vec(1));
endmodule
