// `C #(..)::x` as an argument: a type when the class (or a base class) declares a type of
// that name, else a constant or static property (IEEE 1800-2017 8.25)
class B #(int W = 1);
  typedef logic [W-1:0] word_t;
endclass
class C #(int N = 1, type T = int) extends B #(N);
  localparam int P = N * 2;
  typedef logic [N:0] own_t;
  static int s = 7;
endclass
module top;
  initial begin
    if (C#(3)::P == 6 && $bits(C#(5)::word_t) == 5 && $bits(C#(5)::own_t) == 6
        && $bits(C#(2, byte)::T) == 8 && C#(4)::s == 7 && $bits(C#(6)::P) == 32)
      $display("PASSED");
    else
      $display("FAILED %0d %0d %0d %0d %0d %0d", C#(3)::P, $bits(C#(5)::word_t), $bits(C#(5)::own_t),
               $bits(C#(2, byte)::T), C#(4)::s, $bits(C#(6)::P));
  end
endmodule
