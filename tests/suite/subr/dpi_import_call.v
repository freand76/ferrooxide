// expected
// exit: 1
// Calling an imported DPI function without foreign code ends the
// simulation with a message naming its C name (IEEE 1800-2017 35.5.4).
module top;
  import "DPI-C" c_add = function int add(input int a, input int b);
  int r;
  initial begin
    $display("before");
    #2 r = add(1, 2);
    $display("after");
  end
endmodule
