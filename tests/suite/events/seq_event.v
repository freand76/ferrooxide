// `@seq` (IEEE 1800-2017 9.4.2.4): an event control on a named sequence resumes at the clock
// tick where a match of the sequence ends; with arguments, with the default clocking, and
// in a list with another event.
module t;
  reg clk = 0, a = 0, b = 0;
  event go;
  integer t1 = 0, t2 = 0, t3 = 0, t4 = 0;
  always #5 clk = ~clk;
  default clocking @(posedge clk); endclocking
  sequence ab(x, y);
    @(posedge clk) x ##1 y;
  endsequence
  sequence bb;
    b ##1 b;
  endsequence
  initial begin
    @(ab(a, b)) t1 = $time;
    @(ab(a, b)) t2 = $time;
  end
  initial @bb t3 = $time;
  initial @(bb or go) t4 = $time;
  initial begin
    #10 a = 1;
    #10 a = 0; b = 1;
    #10 a = 1;
    #10 a = 0;
    #10 b = 0;
    #20;
    if (t1 == 25 && t2 == 45 && t3 == 35 && t4 == 35) $display("PASSED");
    else $display("FAILED %0d %0d %0d %0d", t1, t2, t3, t4);
    $finish;
  end
endmodule
