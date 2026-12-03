// in an out-of-body method, `C::T` is the type parameter of the method's class
// (IEEE 1800-2017 8.25.1); outside, `C #(..)::T` names a specialization's
class C #(type T = int);
  T x;
  extern function T get();
endclass
function C::T C::get();
  C::T y = x;
  return y;
endfunction
module top;
  C #(byte)::T z;
  initial begin
    C #(shortint) c = new;
    c.x = -3;
    if ($bits(z) == 8 && $bits(c.get()) == 16 && c.get() == -3) $display("PASSED");
    else $display("FAILED");
  end
endmodule
