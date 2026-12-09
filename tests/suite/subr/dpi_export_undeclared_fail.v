// exit: 1
// An export names a subroutine declared in its own scope (IEEE 1800-2017 35.7).
module top;
  export "DPI-C" function nowhere;
endmodule
