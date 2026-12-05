// expected
// A `%` followed by a letter that is no format (IEEE 1800-2017 21.2.1.2) is printed as
// written and takes no argument; the compiler warns.
module t;
  initial $display("[%y] [%5k] [%d] 100%%", 7);
endmodule
