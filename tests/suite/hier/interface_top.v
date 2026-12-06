// expected
// An interface nothing instantiates is a top-level instance, as a module
// is; one that is instantiated is not.
interface lone(input logic clk);
  logic [3:0] d = 5;
  initial #1 $display("%m d=%0d", d);
endinterface

interface used_if;
  int n = 1;
  initial #2 $display("%m n=%0d", n);
endinterface

module top;
  used_if u();
  initial #3 $display("%m");
endmodule
