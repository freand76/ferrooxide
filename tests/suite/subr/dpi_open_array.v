// args: dpi_open_array.c
// Open array arguments of imported DPI-C subroutines (IEEE 1800-2017 35.5.6.1, H.12):
// an svOpenArrayHandle with the query and access functions, for fixed-size, dynamic
// and queue actuals; an output has the actual's size.
module top;
  import "DPI-C" function int c_osum(input int a[]);
  import "DPI-C" function void c_ofill(output int a[]);
  import "DPI-C" function int c_obits(inout bit [11:0] a[]);
  import "DPI-C" function void c_ologic(inout logic a[]);
  import "DPI-C" function real c_oreal(input real a[]);

  int ok = 1;
  int f[3] = '{1, 2, 3};
  int d[];
  int q[$] = {5, 6};
  int o[4];
  bit [11:0] b[2] = '{12'h00f, 12'h0ff};
  logic l[3] = '{1'b0, 1'b0, 1'bz};
  real r[] = '{0.5, 0.25};

  task check(input bit cond, input string what);
    if (!cond) begin
      $display("FAILED %s", what);
      ok = 0;
    end
  endtask

  initial begin
    check(c_osum(f) == 603, "fixed-size actual");
    d = new[4];
    foreach (d[i]) d[i] = i + 1;
    check(c_osum(d) == 1004, "dynamic actual");
    check(c_osum(q) == 1102, "queue actual");
    d.delete();
    check(c_osum(d) == 0, "empty actual");
    c_ofill(o);
    check(o[0] == 0 && o[1] == 1 && o[2] == 4 && o[3] == 9, "output");
    check(c_obits(b) == 8 * 1000 + 1100, "packed dimension");
    check(b[0] == 12'h100 && b[1] == 12'h0ff, "svPutBitArrElemVecVal");
    c_ologic(l);
    check(l[0] === 1'bx && l[1] === 1'b1 && l[2] === 1'bz, "scalar logic elements");
    check(c_oreal(r) == 0.75, "real elements");
    if (ok) $display("PASSED");
  end
endmodule
