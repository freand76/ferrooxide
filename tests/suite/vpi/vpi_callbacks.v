// expected
// args: vpi_callbacks.c
// VPI callbacks (IEEE 1800-2017 38.36), registered by a library's startup routine:
// value changes of a variable, an array element and a bit (until removed), a delay,
// the read-write and read-only regions, the start of a time, the next time, and the start
// and end of the simulation. Writes from a read-write callback reach the design.
module top;
  integer count = 0;
  reg [7:0] mem [0:3];
  reg [3:-2] v = 0;
  integer d = 0, q = 0;
  always @(d) q = d + 1;
  initial begin
    #10 count = 1;
    mem[2] = 8'h5a;
    mem[1] = 8'h11;
    #10 count = 2;
    v = 6'b001000;
    v = 6'b001100;
    #10 count = 3;
    #10 count = 4;
    v[1] = 0;
    #10 $display("@%0t d=%0d q=%0d", $time, d, q);
  end
endmodule
