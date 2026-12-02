// expected
// Typedefs with unpacked dimensions: the declaration's own dimensions are outer to the type's
// (IEEE 1800-2017 7.4.5: `T1 x[5]` is `logic [7:0] x[5][3]`), nested array typedefs, $bits of
// an array type.
module t;
  typedef logic [7:0] T1[3];
  typedef T1 T2[2];
  T1 x[5];
  T2 y;
  integer i, j;
  initial begin
    $display("%0d %0d %0d", $unpacked_dimensions(x), $size(x, 1), $size(x, 2));
    $display("%0d %0d %0d", $unpacked_dimensions(y), $size(y, 1), $size(y, 2));
    $display("%0d %0d", $bits(T1), $bits(T2));
    for (i = 0; i < 5; i = i + 1)
      for (j = 0; j < 3; j = j + 1)
        x[i][j] = i * 16 + j;
    $display("%h %h %h", x[0][0], x[4][2], x[3][1]);
    y[1][2] = 8'h5a;
    $display("%h %h", y[1][2], y[0][0]);
  end
endmodule
