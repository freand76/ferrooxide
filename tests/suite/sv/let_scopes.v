// `let` declarations in a package and at file scope (IEEE 1800-2017 11.12): used through a
// wildcard or explicit import, as `p::name`, and after a file-scope declaration; the names
// in a package let's body are the package's.
package p;
  localparam int K = 10;
  function automatic int twice(int v); return 2 * v; endfunction
  let max2(a, b) = (a > b) ? a : b;
  let plus_k(x) = x + K;
  let dbl(x) = twice(x) + 0;
endpackage
package q;
  let neg(x) = -x;
endpackage
let add1(x) = x + 1;
module t;
  import p::*;
  import q::neg;
  localparam int K = 100;
  initial begin
    if (max2(3, 7) == 7 && p::max2(9, 2) == 9 && plus_k(1) == 11 && dbl(4) == 8 && add1(4) == 5 && neg(3) == -3 && q::neg(1) == -1)
      $display("PASSED");
    else $display("FAILED %0d %0d %0d %0d %0d %0d", max2(3, 7), p::max2(9, 2), plus_k(1), dbl(4), add1(4), neg(3));
  end
endmodule
