// exit: 1
// args: dpi_call.c
// An exported task that consumes time cannot be called from foreign code here (IEEE
// 1800-2017 35.6 needs the foreign call suspended).
module top;
  export "DPI-C" task t;
  task t();
    #1;
  endtask
endmodule
