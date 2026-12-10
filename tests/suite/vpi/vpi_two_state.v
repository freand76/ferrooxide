// expected
// args: vpi_two_state.c
// Values written through VPI to 2-state variables have no x or z (they become 0, as in
// any assignment to them), at once and delayed; a 4-state variable keeps them. A vector
// of one bit (`logic [0:0]`) is a vector, not a scalar.
module top;
  bit [3:0] b4;
  int i;
  logic [3:0] l4;
  logic [0:0] one;
  logic sc;
  import "DPI-C" context function void probe();
  initial begin
    #1 probe();
    #2 $display("b4=%b i=%0d l4=%b", b4, i, l4);
  end
endmodule
