// expected
// args: vpi_func_result.c
// The result of a function is a variable of the function, not of the module it is
// declared in: the module's variables (vpiReg) leave it out.
module top;
  reg [7:0] r = 1;
  function [7:0] twice(input [7:0] x);
    reg [7:0] t;
    begin
      t = x;
      twice = t + t;
    end
  endfunction
  import "DPI-C" context function void probe();
  initial #1 begin
    r = twice(r);
    probe();
  end
endmodule
