// exit: 1
// `##n` waits for the default clocking block (IEEE 1800-2017 14.11): there is none here.
module t;
  logic clk, a;
  clocking cb @(posedge clk);
    input a;
  endclocking
  initial ##1 $display("x");
endmodule
