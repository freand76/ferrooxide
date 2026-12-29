// exit: 1
// An assignment pattern connected to an output port is a target: only positional items
// (IEEE 1800-2017 10.9).
module child (output logic [3:0] o [2]);
  assign o[0] = 4'd1;
  assign o[1] = 4'd2;
endmodule
module t;
  wire [3:0] a;
  child c (.o('{default: a}));
endmodule
