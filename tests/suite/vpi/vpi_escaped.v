// expected
// args: vpi_escaped.c
// Escaped identifiers through VPI (IEEE 1800-2017 5.6.1): vpiName and vpiFullName with the
// backslash and the ending space, found by those names (in a scope too), with selects
// after them, and among the variables of their scope although they hold dots.
module top;
  reg [3:0] \weird.signal[1] = 1;
  reg [3:0] \(.*|regex) = 2;
  reg \plain = 1;
  import "DPI-C" context function void probe();
  initial begin
    #1 probe();
    #1 $display("weird=%b", \weird.signal[1] );
  end
endmodule
