// A number with a size of zero is an error (IEEE 1800-2017 5.7.1).
// exit: 1
module t;
  initial $display("%h", 0'h5);
endmodule
