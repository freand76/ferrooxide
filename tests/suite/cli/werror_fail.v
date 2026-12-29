// flags: -Werror
// exit: 1
// -Werror: an elaboration warning (here a port of another width) is an error.
module sub(input [3:0] i);
endmodule
module t;
  wire [7:0] w;
  sub u(.i(w));
  initial $display("PASSED");
endmodule
