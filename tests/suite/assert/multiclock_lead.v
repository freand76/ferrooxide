// Several leading clocks without an outer one (IEEE 1800-2017 16.13.3): an attempt starts
// at a tick of any of them, each operand at the first tick of its own clock at or after
// it. Sampled value functions in a multiclocked property work on the ticks of their own
// clock (16.9.3). `local input` formal arguments (16.8.2) are local variables that start
// with the actual argument's value.
module t;
  reg c1 = 0, c2 = 0, a = 1, b = 1, p = 0, q = 0, en = 0;
  reg [3:0] d = 0, out = 0;
  integer both_fail = 0, stable_fail = 0, loc_pass = 0, loc_fail = 0;
  always #5 c1 = ~c1;    // posedges 5, 15, 25, ...
  always #10 c2 = ~c2;   // posedges 10, 30, 50, ...

  // b is 0 at the tick of c2 at 30: the attempts of 15, 25 and 30 wait for it
  assert property ((@(posedge c1) a) and (@(posedge c2) b)) else both_fail++;

  // $rose on the ticks of c1, $stable on those of c2: q at 50 differs from q at 30, not
  // from q at the ticks of c1 before 50
  assert property (@(posedge c1) $rose(p) |=> @(posedge c2) $stable(q)) else stable_fail++;

  // the value of d where the sequence starts, plus one
  sequence later(local input logic [3:0] v);
    (1, v = v + 1) ##1 (out == v);
  endsequence
  assert property (@(posedge c1) en |-> later(d)) loc_pass++; else loc_fail++;

  initial begin
    #28 b = 0;
    #4 b = 1;
    q = 1;       // 32
    #10 p = 1;   // 42: rises at the tick of 45
    #10 p = 0;
  end
  initial begin
    #60 en = 1; d = 4;   // tick at 65
    #10 en = 0; d = 9; out = 5;   // 75: 4 + 1, not 9 + 1
    #10 en = 1; d = 2;   // 85
    #10 en = 0; out = 7; // 95: fails
    #10;
    if (both_fail == 3 && stable_fail == 1 && loc_fail == 1 && loc_pass == 10 - 1)
      $display("PASSED");
    else $display("FAILED %0d %0d %0d %0d", both_fail, stable_fail, loc_fail, loc_pass);
    $finish;
  end
endmodule
