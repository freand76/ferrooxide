// Property operators of IEEE 1800-2017 16.9.8, 16.12.2-16, sequence end points (16.13.5-6),
// local formal arguments (16.8.2) and procedural concurrent assertions (16.14.6).
module m(input clk, a, b, c, input [1:0] k);
  sequence s1(local input int v);
    (a, v = v + 1) ##1 (b == v);
  endsequence
  sequence e1;
    @(posedge clk) a ##1 b;
  endsequence
  default clocking @(posedge clk); endclocking
  assert property (first_match(a ##[1:2] b, $display("m")) |=> c);
  assert property (a |-> nexttime [2] b);
  assert property (a |-> s_always [1:2] b);
  assert property (a |-> eventually [1:2] b);
  assert property (a |-> s_eventually b);
  assert property (a s_until_with b);
  assert property (a #-# b);
  assert property (strong(a ##1 b));
  assert property (accept_on (c) a |=> b);
  assert property (sync_reject_on (c) a |=> b);
  assert property (case (k) 0, 1: a; default: b; endcase);
  assert property (s1(k));
  assert property (a |-> e1.triggered);
  assert property (@(negedge clk) e1.matched);
  always @(posedge clk)
    for (int i = 0; i < 2; i++) assert property (k[i] |=> c);
endmodule
