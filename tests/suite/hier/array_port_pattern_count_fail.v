// exit: 1
// An assignment pattern with too few values for the array port is an error
// (IEEE 1800-2017 10.9.1).
module child (input logic [3:0] i [3]);
endmodule
module t;
  child c (.i('{4'd1, 4'd2}));
endmodule
