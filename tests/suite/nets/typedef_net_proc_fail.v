// exit: 1
// A net of a type name takes no procedural assignment.
module t;
  typedef logic [3:0] T;
  wire T w;
  initial w = 2;
endmodule
