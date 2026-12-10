// exit: 1
// args: dpi_open_dims_fail.c
// An open array of two unpacked dimensions is given an array of one (IEEE 1800-2017
// 35.5.6.1: the actual has as many unpacked dimensions as the formal).
module t;
  import "DPI-C" function void g(input int a[][]);
  int y[4];
  initial g(y);
endmodule
