// Local variables of named sequences and properties (IEEE 1800-2017 16.10): assigned in a
// match item (or by an initializer at the attempt's first tick) on sampled values, read a
// fixed number of ticks later, with the variable's type.
module t;
  reg clk = 0, valid = 1;
  reg [7:0] in = 0, d1 = 0, d2 = 0;
  integer ok_pass = 0, ok_fail = 0, bad_fail = 0, two_fail = 0, two_pass = 0, init_fail = 0, wrap_fail = 0;
  always #5 clk = ~clk;
  always @(negedge clk) in <= in + 1;
  always @(posedge clk) begin d1 <= in; d2 <= d1; end
  // d2 is in two ticks late
  property late(n);
    int x;
    @(posedge clk) (valid, x = in) |-> ##n (d2 == x);
  endproperty
  sequence chain;
    int x, y;
    (valid, x = in) ##1 (1, y = x + 1) ##1 (d2 + 1 == y);
  endsequence
  property init;
    int z = 5;
    @(posedge clk) valid |=> z == 5;
  endproperty
  // the variable's type: 8 bits wrap
  property wrap;
    bit [7:0] w;
    @(posedge clk) (in == 255, w = in + 1) |-> w == 0;
  endproperty
  a_ok: assert property (late(2)) ok_pass++; else ok_fail++;
  a_bad: assert property (late(1)) else bad_fail++;
  a_two: assert property (@(posedge clk) chain) two_pass++; else two_fail++;
  a_init: assert property (init) else init_fail++;
  a_wrap: assert property (wrap) else wrap_fail++;
  initial begin
    #2700;
    if (ok_pass > 200 && ok_fail == 0 && bad_fail > 200 && two_pass > 200 && two_fail == 0 && init_fail == 0 && wrap_fail == 0)
      $display("PASSED");
    else $display("FAILED %0d %0d %0d %0d %0d %0d %0d", ok_pass, ok_fail, bad_fail, two_pass, two_fail, init_fail, wrap_fail);
    $finish;
  end
endmodule
