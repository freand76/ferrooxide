// exit: 1
// An array port connected to an array of another shape is an error (IEEE 1800-2017 7.6).
module child (input logic [3:0] i [2]);
endmodule
module t;
  logic [3:0] x [3];
  child c (.i(x));
endmodule
