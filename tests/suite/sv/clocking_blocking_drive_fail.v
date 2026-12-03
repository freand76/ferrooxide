// exit: 1
// A clocking block output is driven with a nonblocking assignment only (IEEE 1800-2017 14.16).
module t;
  logic clk, b;
  clocking cb @(posedge clk);
    output b;
  endclocking
  initial cb.b = 1;
endmodule
