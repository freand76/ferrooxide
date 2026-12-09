// Imports from a library loaded with -sv_root/-sv_lib (IEEE 1800-2017 35.3).
module top;
  import "DPI-C" function int lib_mul(input int a, input int b);
  import "DPI-C" function logic lib_bit(input logic [7:0] v, input int i);
  initial
    if (lib_mul(6, 7) == 42 && lib_bit(8'b0z1x_0000, 6) === 1'bz && lib_bit(8'b0z1x_0000, 4) === 1'bx)
      $display("PASSED");
    else
      $display("FAILED");
endmodule
