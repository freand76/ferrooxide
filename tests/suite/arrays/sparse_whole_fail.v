// exit: 1
// A sparsely stored array (too large for memory) can only be used element by element:
// a whole-array assignment would copy every element.
module top;
  logic [63:0] a [1 << 24], b [1 << 24];
  initial a = b;
endmodule
