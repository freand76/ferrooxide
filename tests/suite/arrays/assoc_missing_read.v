// expected
// Reading an associative array entry that does not exist gives the default value with a
// warning (IEEE 1800-2017 7.8.6); not when the array has a default of its own (7.9.11).
module t;
  int a[int];
  int d[string] = '{default: 9};
  initial begin
    a[1] = 10;
    $display("%0d %0d", a[1], a[2]);
    $display("%0d", d["x"]);
  end
endmodule
