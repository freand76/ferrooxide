// expected
// A string continued with a backslash before the newline: later lines keep their numbers
// (IEEE 1800-2017 5.9).
module t;
  initial begin
    $display("one \
two");
    $display("line %0d", `__LINE__);
  end
endmodule
