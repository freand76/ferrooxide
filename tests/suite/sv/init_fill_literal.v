// An unsized fill literal as a variable's initializer fills its whole width (IEEE
// 1800-2017 5.7.1), as in an assignment.
module t;
  reg [2:0] a = 'x;
  logic [70:0] b = 'z;
  reg [7:0] c = 'hx;
  bit [3:0] d = '1;
  initial #1
    if (a === 3'bxxx && b === {71{1'bz}} && c === 8'hxx && d === 4'hf) $display("PASSED");
    else $display("FAILED %b %b %b", a, b[70:68], c);
endmodule
