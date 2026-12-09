// A class's constants used by its package's parameters and typedefs, which are
// elaborated before the package's classes (IEEE 1800-2017 8.18, 8.25)
package p;
  class C #(int W = 8);
    bit [W-1:0] x;
  endclass
  class SFR;
    localparam aw = 16;
    parameter dw = 32;
  endclass
  localparam int K = SFR::aw + 1;
  typedef C #(SFR::aw) T;
endpackage

module top;
  import p::*;
  wire [SFR::dw-1:0] w;
  initial begin
    T t = new;
    if ($bits(t.x) == 16 && $bits(w) == 32 && p::K == 17) $display("PASSED");
    else $display("FAILED %0d %0d %0d", $bits(t.x), $bits(w), p::K);
  end
endmodule
