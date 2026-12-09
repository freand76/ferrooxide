// The end points of sequences (IEEE 1800-2017 16.13.5-6): `s.triggered` is true in the rest
// of the time step where `s` matched, from its Observed region (so not for procedural code
// at the same edge before it); `s.matched` in a sequence of another clock is true at its
// first tick at or after the match.
module t;
  reg clk1 = 0, clk2 = 0, a = 0, b = 0, c = 0;
  integer t_cnt = 0, m_cnt = 0, bad = 0, c_pass = 0, c_fail = 0;
  time t_wait = 0;
  always #5 clk1 = ~clk1;   // posedges 5, 15, 25, ...
  always #15 clk2 = ~clk2;  // posedges 15, 45, 75, 105

  sequence e1;
    @(posedge clk1) a ##1 b;
  endsequence

  cover property (@(posedge clk1) e1.triggered) t_cnt++;
  cover property (@(posedge clk2) e1.matched) m_cnt++;
  assert property (@(posedge clk1) c |-> e1.triggered) else c_fail++;
  cover property (@(posedge clk1) c |-> e1.triggered) c_pass++;
  always @(posedge clk1) if (e1.triggered) bad++;
  initial begin
    wait (e1.triggered);
    t_wait = $time;
  end

  // e1 ends at 35 and 75; c at 55 (no end point) and 75
  initial begin
    #20 a = 1;
    #10 a = 0; b = 1;
    #10 b = 0;
    #10 c = 1;
    #10 c = 0; a = 1;
    #10 a = 0; b = 1; c = 1;
    #10 b = 0; c = 0;
    #30;
    if (t_cnt == 2 && m_cnt == 2 && bad == 0 && c_pass == 1 && c_fail == 1 && t_wait == 35)
      $display("PASSED");
    else $display("FAILED %0d %0d %0d %0d %0d %0t", t_cnt, m_cnt, bad, c_pass, c_fail, t_wait);
    $finish;
  end
endmodule
