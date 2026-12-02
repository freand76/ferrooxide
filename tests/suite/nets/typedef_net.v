// A net declared with a type name (`wire T w`, IEEE 1800-2017 6.7.1) is a net of that
// type: several continuous assignments resolve, not a variable.
module t;
  typedef logic [3:0] T;
  wire T w;
  assign w = 4'b0011;
  assign w = 4'b0101;
  initial begin
    #1;
    if (w !== 4'b0xx1) $display("FAILED: w = %b", w);
    else $display("PASSED");
  end
endmodule
