// args: dpi_package.c
// DPI-C imports declared in a package, called from a class method, a recursive function,
// a combinational process and a function's output argument.
package p;
  import "DPI-C" function int pkg_scale(input int a);
  import "DPI-C" function longint pkg_acc(input longint a, input longint b);
  import "DPI-C" function void pkg_split(input bit [63:0] v, output int hi, output int lo);
  class Acc;
    longint total;
    function void add(longint x);
      total = pkg_acc(total, x);
    endfunction
  endclass
endpackage

module top;
  import p::*;
  int a = 1, y;
  always_comb y = pkg_scale(a);

  function automatic int sum_scaled(int n);
    return n == 0 ? 0 : pkg_scale(n) + sum_scaled(n - 1);
  endfunction

  initial begin
    Acc acc = new;
    int hi, lo;
    bit ok = 1;
    for (int k = 1; k <= 4; k++) acc.add(k);
    if (acc.total != 10) begin $display("FAILED method %0d", acc.total); ok = 0; end
    if (sum_scaled(4) != 30) begin $display("FAILED recursion %0d", sum_scaled(4)); ok = 0; end
    #1 if (y != 3) begin $display("FAILED comb %0d", y); ok = 0; end
    a = 5;
    #1 if (y != 15) begin $display("FAILED comb %0d", y); ok = 0; end
    pkg_split(64'h0000_0007_ffff_fff9, hi, lo);
    if (hi != 7 || lo != -7) begin $display("FAILED outputs %0d %0d", hi, lo); ok = 0; end
    if (ok) $display("PASSED");
  end
endmodule
