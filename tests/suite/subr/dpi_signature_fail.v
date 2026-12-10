// exit: 1
// args: dpi_signature_fail.c
// An import and an export of one C name must have the same signature (IEEE 1800-2017
// 35.5.4): here an int argument and a byte argument.
module top;
  import "DPI-C" twice = function int c_twice(input int a);
  export "DPI-C" twice = function sv_twice;
  function int sv_twice(input byte a);
    return 2 * a;
  endfunction
  initial $display("%0d", c_twice(3));
endmodule
