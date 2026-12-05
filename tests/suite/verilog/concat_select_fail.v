// -g2005: a select of a concatenation is SystemVerilog only (IEEE 1800-2017 A.8.4).
// flags: -g2005
// exit: 1
module t;
  reg [3:0] a, b;
  initial $display("%h", {a, b}[3:0]);
endmodule
