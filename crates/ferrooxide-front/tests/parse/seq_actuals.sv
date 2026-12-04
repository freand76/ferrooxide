module m;
  logic k, a, b;
  sequence s(x); x; endsequence
  property p(st, clk_e); @clk_e st |=> b; endproperty
  cover property (@(posedge k) s(a ##1 b));
  assert property (p(a, posedge k or negedge b));
endmodule
