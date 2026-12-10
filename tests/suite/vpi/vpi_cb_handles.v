// expected
// args: vpi_cb_handles.c
// Callback handles belong to the simulator: a chain of one-shot callbacks (each
// registering the next) reuses the handles of those that ended instead of piling up new
// ones; releasing a callback's handle is harmless (the callback still runs).
module top;
  import "DPI-C" context function void start();
  initial begin
    start();
    #2000 $display("done at %0t", $time);
  end
endmodule
