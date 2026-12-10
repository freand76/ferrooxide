// expected
// args: dpi_enum.c
// Enum arguments and results of imported functions go to C as their base types (IEEE
// 1800-2017 35.5.6): int, byte, a packed bit vector.
module t;
  typedef enum {R, G, B} c_t;
  typedef enum bit [3:0] {A = 3, Z = 9} n_t;
  typedef enum byte {X1 = 5} b_t;
  import "DPI-C" function c_t nx(input c_t c);
  import "DPI-C" function void pr(input b_t b, input n_t n);
  c_t c = G;
  initial begin
    c = nx(c);
    $display("%s", c.name());
    pr(X1, Z);
  end
endmodule
