// exit: 1
// An assignment pattern connected to an output port is a target: a constant is no target
// (IEEE 1800-2017 23.3.3).
module child (output logic [3:0] o [2]);
  assign o[0] = 4'd1;
  assign o[1] = 4'd2;
endmodule
module t;
  wire [3:0] a;
  child c (.o('{4'd3, a}));
endmodule
