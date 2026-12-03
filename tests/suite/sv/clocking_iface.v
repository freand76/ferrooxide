// expected
// A clocking block of an interface instance: `@(b.cb)`, `b.cb.data`, `b.cb.valid <= v`,
// also through a virtual interface handle.
`timescale 1ns/1ns
interface bus(input logic clk);
  logic [7:0] data;
  logic valid;
  clocking cb @(posedge clk);
    input data;
    output valid;
  endclocking
endinterface
module t;
  logic clk = 0;
  always #5 clk = ~clk;
  bus b(clk);
  virtual bus vb;
  initial begin
    b.data = 3;
    vb = b;
    @(b.cb);
    $display("%0t %0d", $time, b.cb.data);
    b.cb.valid <= 1;
    @(b.cb);
    $display("%0t %b", $time, b.valid);
    @(vb.cb);
    $display("%0t vif %0d", $time, vb.cb.data);
    vb.cb.valid <= 0;
    @(vb.cb);
    $display("%0t %b", $time, b.valid);
    $finish;
  end
endmodule
