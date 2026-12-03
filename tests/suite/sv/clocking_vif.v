// expected
// Clocking blocks of interfaces, used by name and through virtual interfaces (from a
// class task, as a testbench driver does): sampled inputs, drives with an output skew
// (#1), a drive of a signal renamed in the block (`output data_o = data`), `##1` of a drive.
`timescale 1ns/1ns
interface bus(input logic clk);
  logic [7:0] data = 0;
  logic valid = 0;
  clocking cb @(posedge clk);
    input data;
    output #1 valid;
    output data_o = data;
  endclocking
endinterface
class drv;
  virtual bus vif;
  task run(int n);
    repeat (n) begin
      @(vif.cb);
      vif.cb.valid <= 1;
      vif.cb.data_o <= vif.cb.data + 1;
      $display("%0t sampled %0d", $time, vif.cb.data);
    end
    vif.cb.valid <= ##1 0;
  endtask
endclass
module t;
  logic clk = 0;
  always #5 clk = ~clk;
  bus b(clk);
  drv d;
  initial begin
    d = new;
    d.vif = b;
    d.run(3);
    #30 $display("%0t valid %b data %0d", $time, b.valid, b.data);
    $finish;
  end
  always @(b.valid) $display("%0t valid=%b", $time, b.valid);
endmodule
