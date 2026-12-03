// expected
// ?: with an unknown condition: bits where both sides are the same 0 or 1 are kept, all
// others are x, also z with z (IEEE 1364-2005 5.1.13, table 5-21)
module top;
  reg s;
  reg [3:0] a, b;
  wire [3:0] w = s ? a : b;
  wire n = s ? 1'bz : 1'bz;
  localparam [3:0] P = 1'bx ? 4'bz01x : 4'bz11x;
  initial begin
    s = 1'bx;
    a = 4'b10zx; b = 4'b11zx;
    #1 $display("%b %b %b %b", w, n, s ? 4'bz01x : 4'bz11x, P);
    a = 4'b1100; b = 4'b1010;
    #1 $display("%b", w);
  end
endmodule
