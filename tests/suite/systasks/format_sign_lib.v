// expected
// Zero padding of a negative decimal goes after the sign; %l prints the library binding and
// takes no argument (IEEE 1800-2017 21.2.1.1, 21.2.1.3).
module leaf;
  initial begin : blk
    #1 $display("[%l] [%m] [%0d]", 3);
  end
endmodule
module t;
  integer n = -5;
  leaf u();
  initial begin
    $display("[%05d] [%5d] [%05d] [%-5d]", n, n, 42, n);
    $display("[%L] [%d]", 7);
  end
endmodule
