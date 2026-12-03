// exit: 1
// The initializer of new[n](v) must be an array (IEEE 1800-2017 7.5.1).
module test;
  real r[];
  initial r = new[3](1.5);
endmodule
