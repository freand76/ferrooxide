// args: dpi_open_multi.c
// Open arrays given fixed-size arrays (IEEE 1800-2017 35.5.6.1, H.12): C sees the actual's
// dimensions and bounds, indexes elements by them (svGetArrElemPtr2/3 and the variadic
// functions), and its writes reach the actual.
module t;
  import "DPI-C" function int grid(inout int a[][]);
  import "DPI-C" function int cube(inout logic a[][][]);
  import "DPI-C" function int words(inout bit [11:0] a[][]);
  import "DPI-C" function void fill(output int a[]);
  int x[2:0][5:7];
  logic m[0:1][1:0][0:2];
  bit [11:0] w[1:0][0:1];
  int z[3:6];
  int bad;
  initial begin
    foreach (x[i, j]) x[i][j] = 10 * i + j;
    bad = grid(x);
    if (x[1][6] !== -16 || x[1][5] !== 15) begin
      $display("FAILED grid write %0d", x[1][6]);
      bad++;
    end
    foreach (m[i, j, k]) m[i][j][k] = 1'bx;
    m[0][0][0] = 0;
    m[0][1][1] = 1;
    m[1][0][1] = 1'bz;
    bad += cube(m);
    if (m[0][0][2] !== 1'bz || m[1][1][0] !== 1'b1 || m[0][1][1] !== 1'b1) begin
      $display("FAILED cube write");
      bad++;
    end
    w[1][0] = 'habc;
    w[0][1] = 'h123;
    w[1][1] = 'h456;
    bad += words(w);
    if (w[0][0] !== 'hfed) begin
      $display("FAILED words write %h", w[0][0]);
      bad++;
    end
    fill(z);
    if (z[3] !== 9 || z[6] !== 36) begin
      $display("FAILED fill %0d %0d", z[3], z[6]);
      bad++;
    end
    if (!bad) $display("PASSED");
  end
endmodule
