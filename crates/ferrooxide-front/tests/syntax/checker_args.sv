checker c(input logic a, sequence s, property q, event clk = $inferred_clock, untyped u);
endchecker
module m;
  c u1(x, a ##1 b, @(posedge k) x[*1:$] ##1 y, posedge k or negedge r, .u(z));
  always @(posedge k) begin
    if (en) c u2(x, y, z, edge k, w);
  end
  assert property (@(posedge k) w ##1 @(negedge k) x |=> y);
endmodule
