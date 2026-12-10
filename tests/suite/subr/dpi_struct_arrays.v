// args: dpi_struct_arrays.c
// Unpacked struct arguments with members that are unpacked arrays (a C array of the
// elements, the left index first) or packed arrays (one vector), IEEE 1800-2017 H.7.4,
// H.7.6.
module t;
  typedef struct {
    int a[3];
    byte tag;
    logic l[2];
    bit [1:0][7:0] p;
    logic [7:0] q[2];
  } rec_t;
  import "DPI-C" function int c_check(input rec_t s);
  import "DPI-C" function void c_make(output rec_t s);
  rec_t x, y;
  int bad;
  initial begin
    x.a = '{10, 20, 30};
    x.tag = "T";
    x.l = '{1'b1, 1'bx};
    x.p = 16'hbeef;
    x.q = '{8'h12, 8'hxx};
    bad = c_check(x);
    c_make(y);
    if (y.a[0] !== 0 || y.a[1] !== -1 || y.a[2] !== -2 || y.tag !== "M" || y.l[0] !== 1'bz || y.l[1] !== 1'b0) begin
      $display("FAILED make a/tag/l");
      bad++;
    end
    if (y.p !== 16'h1234) begin
      $display("FAILED make p");
      bad++;
    end
    if (y.q[0] !== 8'haa || y.q[1] !== 8'b0000xxxx) begin
      $display("FAILED make q %b %b", y.q[0], y.q[1]);
      bad++;
    end
    if (!bad) $display("PASSED");
  end
endmodule
