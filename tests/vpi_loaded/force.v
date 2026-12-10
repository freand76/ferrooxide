// A force from a VPI library that a startup routine loaded (tests/vpi_loaded/impl.c, at
// time 1) holds against the design's writes to the variable until released.
module top;
  reg [7:0] a = 0, r;
  always @* r = a;
  initial begin
    #2 a = 4;
    #1 if (r === 8'd5) $display("PASSED");
    else $display("FAILED: r = %0d", r);
  end
endmodule
