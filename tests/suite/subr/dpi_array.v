// args: dpi_array.c
// Fixed-size unpacked array arguments of imported DPI-C subroutines (IEEE 1800-2017
// H.7.5, H.11): a pointer to a C array of the elements, the left index first, for
// inputs, outputs and inouts of each element kind.
module top;
  import "DPI-C" function int c_sum(input int a[4]);
  import "DPI-C" function void c_fill(output int a[3:0]);
  import "DPI-C" function void c_bytes(inout byte a[3]);
  import "DPI-C" function void c_reals(input real a[2], output real b[2]);
  import "DPI-C" function void c_bits(inout bit a[4]);
  import "DPI-C" function void c_logics(inout logic a[3]);
  import "DPI-C" function void c_vecs(inout bit [39:0] a[3]);
  import "DPI-C" function void c_lvecs(inout logic [3:0] a[2]);
  import "DPI-C" function int c_md(input int a[2][1:3]);
  import "DPI-C" function int c_strs(input string a[2], output string b[2]);

  int ok = 1;
  int a[4] = '{1, 2, 3, 4};
  int d[3:0];
  byte b3[3] = '{-1, 5, 127};
  real r[2] = '{1.5, -2.0}, r2[2];
  bit bt[4] = '{1, 0, 0, 1};
  logic lg[3];
  bit [39:0] v[3] = '{40'h1_0000_0000, 40'hff_ffff_ffff, 40'h5};
  logic [3:0] lv[2] = '{4'b1010, 4'b0011};
  int m[2][1:3] = '{'{1, 2, 3}, '{4, 5, 6}};
  string s[2] = '{"abc", "de"}, t[2];

  task check(input bit cond, input string what);
    if (!cond) begin
      $display("FAILED %s", what);
      ok = 0;
    end
  endtask

  initial begin
    check(c_sum(a) == 1 + 4 + 9 + 16, "input int array");
    c_fill(d);
    check(d[3] == 0 && d[2] == 10 && d[1] == 20 && d[0] == 30, "output, descending range");
    c_bytes(b3);
    check(b3[0] == 0 && b3[1] == 6 && b3[2] == -128, "byte inout");
    c_reals(r, r2);
    check(r2[0] == 3.0 && r2[1] == -4.0, "real arrays");
    c_bits(bt);
    check(bt[0] == 0 && bt[1] == 1 && bt[2] == 1 && bt[3] == 0, "svBit array");
    c_logics(lg);
    check(lg[0] === 1'bx && lg[1] === 1'bz && lg[2] === 1'b1, "svLogic array");
    c_vecs(v);
    check(v[0] == 40'h1 && v[1] == 40'h1_0000_0000 && v[2] == 40'h2_0000_0006, "svBitVecVal array");
    c_lvecs(lv);
    check(lv[0] === 4'b0101 && lv[1] === 4'b110z, "svLogicVecVal array");
    check(c_md(m) == 123456, "two dimensions");
    check(c_strs(s, t) == 32 && t[0] == "de" && t[1] == "C", "string arrays");
    if (ok) $display("PASSED");
  end
endmodule
