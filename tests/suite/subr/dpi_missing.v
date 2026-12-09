// args: dpi_missing.c
// expected
// exit: 1
// With foreign code loaded, a call of an import whose C function is not in it ends the
// simulation; an import that is never called needs none (IEEE 1800-2017 35.5).
module top;
  import "DPI-C" function int c_present(input int a);
  import "DPI-C" function int c_absent(input int a);
  import "DPI-C" function int c_never(input int a);
  initial begin
    $display("%0d", c_present(1));
    #1 $display("%0d", c_absent(1));
    $display("not reached");
  end
endmodule
