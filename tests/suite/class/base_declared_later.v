// a base class declared after the class that extends it, through a forward typedef
// (IEEE 1800-2017 6.18, 8.13)
typedef class B;
class A extends B;
  function int f(); return g() + 1; endfunction
endclass
class B;
  int x = 4;
  function int g(); return x * 10; endfunction
endclass
module top;
  initial begin
    A a = new;
    if (a.f() == 41 && a.x == 4) $display("PASSED");
    else $display("FAILED");
  end
endmodule
