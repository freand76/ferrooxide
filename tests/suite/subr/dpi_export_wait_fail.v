// exit: 1
// expected
// args: dpi_export_wait_fail.c
// An exported task that consumes time called from an imported function: a function
// cannot wait (IEEE 1800-2017 35.6); the simulation stops with an error.
module top;
  export "DPI-C" task t;
  import "DPI-C" context function int c_f();
  task t();
    #1;
  endtask
  initial begin
    int r;
    r = c_f();
    $display("not reached");
  end
endmodule
