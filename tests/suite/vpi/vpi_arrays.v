// expected
// args: vpi_arrays.c
// VPI objects of unpacked arrays (IEEE 1800-2017 37.17, 37.19): the ranges of their
// dimensions (vpiRange, vpiLeftRange/vpiRightRange, either direction), subarrays of a
// multi-dimensional array by index and by name, their elements iterated, parents, and
// elements written through them; the packed dimensions of vectors and packed subarrays
// (`p3[1]`, `p3[1][2]`) read and written by index; a packed array of structs
// (vpiPackedArrayVar, its elements vpiStructVar).
typedef struct packed { logic [3:0] a; logic [3:0] b; } ps_t;
module top;
  reg [7:0] down [7:4];
  reg [7:0] up [4:7];
  reg [7:0] two [0:1][31:28];
  wire [3:0] nets [2:0][1:0];
  logic [1:0][2:0][3:0] p3 = 24'h123456;
  logic [5:4][0:2][1:-1] pm;
  ps_t [1:0][2:0] ps = 48'h0123456789ab;
  import "DPI-C" context function void probe();
  initial begin
    for (int i = 4; i <= 7; i++) begin down[i] = i; up[i] = 8'h10 + i; end
    for (int i = 0; i <= 1; i++) for (int j = 28; j <= 31; j++) two[i][j] = 16 * i + j;
    #1 probe();
    #1 $display("two[1][29]=%0d down[5]=%0d", two[1][29], down[5]);
    $display("p3=%h pm[4]=%b", p3, pm[4]);
  end
endmodule
