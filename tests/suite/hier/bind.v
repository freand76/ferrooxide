// `bind` (IEEE 1800-2017 23.11): an instance in each instance of the target module, its
// connections in the target's scope (`.*` too); from file scope or from a module, before
// or after the target's declaration, with parameter values.
bind cnt watch #(.W(4)) w1 (.*);

module cnt (input clk);
  reg [3:0] q = 0;
  always @(posedge clk) q <= q + 1;
endmodule

module watch #(parameter W = 1) (input clk, input [W-1:0] q);
  integer seen = 0;
  always @(posedge clk) if (q == W - 1) seen = seen + 1;
endmodule

module peek (input [3:0] v, output [3:0] twice);
  assign twice = v * 2;
endmodule

module t;
  reg clk = 0;
  cnt c1 (clk), c2 (clk);
  bind cnt peek p (.v(q), .twice());
  initial begin
    repeat (5) begin #5 clk = 1; #5 clk = 0; end
    if (c1.w1.seen == 1 && c2.w1.seen == 1 && c1.p.twice == 10 && c2.p.v == 5) $display("PASSED");
    else $display("FAILED %0d %0d %0d", c1.w1.seen, c2.w1.seen, c1.p.twice);
  end
endmodule
