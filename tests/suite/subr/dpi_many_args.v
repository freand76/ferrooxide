// args: dpi_many_args.c
// Imported functions with more arguments than C passes in registers, integer and
// floating-point ones mixed (IEEE 1800-2017 35.5.6, H.7): each reaches C in its place.
module t;
  import "DPI-C" function longint sum_mixed(
    int i0, real d0, byte c1, shortreal f0, int i2, real d1, shortint s3, int i4,
    real d2, real d3, int i5, int i6, real d4, int i7, int i8, real d5,
    int i9, real d6, int i10, real d7, int i11, real d8, shortreal f1, int i12,
    longint i13, real d9, int i14, int i15, int i16, string s,
    int i17, shortreal f2, output int out);
  import "DPI-C" function real weigh(real a, real b, real c, real d, real e, real f,
    real g, real h, real i, real j, real k, int x, real l);
  import "DPI-C" function shortreal halve(shortreal a, shortreal b, shortreal c,
    shortreal d, shortreal e, shortreal f, shortreal g, shortreal h, shortreal i,
    shortreal j);
  int n, bad;
  longint r;
  real w;
  shortreal h;
  initial begin
    r = sum_mixed(1, 0.5, -2, 1.5, 3, 0.25, -4, 5, 1.0, 2.0, 6, 7, 3.0, 8, 9, 4.0,
                  10, 5.0, 11, 6.0, 12, 7.0, 2.5, 13, 64'd14, 8.0, 15, 16, 17, "hello",
                  18, 3.0, n);
    // ints: 1-2+3-4+5+..+18 = 159; reals: 36.75; floats: 7.0
    if (r !== 159 * 1000000 + 3675 * 100 + 7) begin
      $display("FAILED sum_mixed %0d", r);
      bad++;
    end
    if (n !== 5) begin
      $display("FAILED out %0d", n);
      bad++;
    end
    w = weigh(1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 100, 7, 1000);
    if (w != 55 + 1100 + 12000 + 7000) begin
      $display("FAILED weigh %f", w);
      bad++;
    end
    h = halve(1, 2, 3, 4, 5, 6, 7, 8, 9, 10);
    if (h != 27.5) begin
      $display("FAILED halve %f", h);
      bad++;
    end
    if (!bad) $display("PASSED");
  end
endmodule
