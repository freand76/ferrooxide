// exit: 1
// outside a parameterized class, `C::T` needs parameter values (IEEE 1800-2017 8.25.1)
class C #(type T = int);
  T x;
endclass
module top;
  C::T z;
endmodule
