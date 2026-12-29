// exit: 1
// An inout port connects to nets, also in an assignment pattern (IEEE 1800-2017 23.3.3).
module child (inout wire [3:0] v [2]);
endmodule
module t;
  wire [3:0] a;
  logic [3:0] b;
  child c (.v('{a, b}));
endmodule
