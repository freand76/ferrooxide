// a parameter inherited from one interface class along two paths is no conflict
// (IEEE 1800-2017 8.26.6)
interface class A; parameter int W = 1; endclass
interface class B extends A; endclass
interface class D extends A; endclass
interface class C extends B, D; endclass
class K implements C; endclass
module top;
  initial begin
    K k = new;
    if (k != null) $display("PASSED");
  end
endmodule
