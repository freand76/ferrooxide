// A top module with a defparam still has its constant functions (IEEE 1800-2017 13.4.3)
// for its parameters, and a function of an imported package.
package pk;
  function automatic integer twice(input integer x); return 2 * x; endfunction
endpackage
module sub;
  parameter W = 1;
endmodule
module t;
  import pk::*;
  function automatic integer fact(input integer n);
    fact = n <= 1 ? 1 : n * fact(n - 1);
  endfunction
  localparam integer P = fact(5);
  localparam integer Q = twice(P);
  sub u3();
  defparam u3.W = 3;
  initial begin
    if (P == 120 && Q == 240 && u3.W == 3) $display("PASSED");
    else $display("FAILED: %0d %0d %0d", P, Q, u3.W);
  end
endmodule
