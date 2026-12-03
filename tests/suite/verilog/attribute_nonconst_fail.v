// The value of an attribute must be a constant expression (IEEE 1800-2017 5.12).
// exit: 1
module m;
  integer n;
  (* keep = n *)
  initial n = 1;
endmodule
