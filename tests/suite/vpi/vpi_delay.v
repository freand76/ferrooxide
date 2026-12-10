// expected
// args: vpi_delay.c
// vpi_put_value with a delay (IEEE 1800-2017 38.34): transport writes all happen; an
// inertial write cancels the pending inertial write of the same object; elements and
// bits; a zero delay writes in the NBA region of the time step, not at once.
module top;
  integer a = 0, b = 0, d = 0;
  reg [7:0] m [0:1];
  reg [3:0] c = 0;
  import "DPI-C" context function void schedule();
  initial begin
    m[1] = 0;
    #10 schedule();
    $display("@%0t d=%0d", $time, d);
  end
  always @(d) $display("@%0t d=%0d after the write", $time, d);
  always @(a or b or m[1] or c) $display("@%0t a=%0d b=%0d m1=%h c=%b", $time, a, b, m[1], c);
endmodule
