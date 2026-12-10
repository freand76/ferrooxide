// expected
// args: vpi_coincident.c
// Value-change callbacks of changes in the same update: a callback registered on b while
// the callbacks of a's change run is called for b's change that came after a's (as if each
// change's callbacks ran when it happened), once.
module top;
  reg a = 0, b = 0;
  import "DPI-C" context function void start();
  initial begin
    start();
    #10 a <= 1; b <= 1;
    #10 $display("done");
  end
endmodule
