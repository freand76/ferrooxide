// packed dimensions after a class's typedef and type parameter (`C::L [3:0]`, in an
// out-of-body method): outer to the type's own (IEEE 1800-2017 7.4.1)
class C #(type T = bit);
  typedef logic L;
  extern function int f();
endclass
function int C::f();
  C::L [3:0] a = 4'b1010;
  C::T [7:0] b = 8'hff;
  return $bits(a) * 100 + $bits(b) + a[1];
endfunction
module top;
  initial begin
    C c = new;
    if (c.f() == 409) $display("PASSED");
    else $display("FAILED %0d", c.f());
  end
endmodule
