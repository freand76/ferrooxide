// A virtual interface type with parameter values (IEEE 1800-2017 25.9): handles of
// instances with these values, in a class and in a type parameter of a class; an access
// through the handle uses that instance's widths.
interface bus #(parameter W = 4) (input bit clk);
  logic [W-1:0] data;
  task put(input logic [W-1:0] v);
    @(posedge clk) data <= v;
  endtask
endinterface
typedef virtual bus #(8) bus8_t;
class Holder #(type T = int);
  T h;
endclass
class Drv #(int W = 8);
  virtual bus #(W) vif;
  task run(input logic [W-1:0] v);
    vif.put(v);
  endtask
endclass
module t;
  bit clk = 0;
  always #5 clk = ~clk;
  bus #(8) b8(clk);
  bus #(.W(16)) b16(clk);
  Drv #(8) d8 = new;
  Drv #(16) d16 = new;
  Holder #(bus8_t) hold = new;
  initial begin
    d8.vif = b8;
    d16.vif = b16;
    hold.h = b8;
    fork
      d8.run(8'hA5);
      d16.run(16'hBEEF);
    join
    #1;
    if (b8.data === 8'hA5 && b16.data === 16'hBEEF && hold.h.data === 8'hA5 && $bits(d16.vif.data) == 16)
      $display("PASSED");
    else
      $display("FAILED: %h %h", b8.data, b16.data);
    $finish;
  end
endmodule
