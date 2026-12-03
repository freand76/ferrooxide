// A base class named through a package that exports it (`extends q::D`, IEEE 1800-2017
// 26.6): the class of the package that declares it.
package p;
  class D;
    int v = 3;
  endclass
endpackage

package q;
  import p::D;
  export p::D;
endpackage

class A extends q::D;
  function int get();
    return v + 1;
  endfunction
endclass

module test;
  initial begin
    A a = new;
    if (a.v != 3 || a.get() != 4) $display("FAILED %0d", a.v);
    else $display("PASSED");
  end
endmodule
