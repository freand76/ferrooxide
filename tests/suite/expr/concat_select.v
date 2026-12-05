// A bit or part select of a concatenation (IEEE 1800-2017 A.8.4, 11.4.12).
module t;
  reg [3:0] a = 4'h5, b = 4'ha;
  initial begin
    if ({a, b}[3:0] === 4'ha && {a, b}[7] === 1'b0 && {2{a}}[5:2] === 4'h5) $display("PASSED");
    else $display("FAILED: %h", {a, b}[3:0]);
  end
endmodule
