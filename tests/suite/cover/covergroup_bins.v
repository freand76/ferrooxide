// Covergroup bins and coverage numbers (IEEE 1800-2017 19.5, 19.11):
// explicit, array and fixed-count bins, automatic bins, ignore_bins, a
// cross, and the weighted average over the items.
module top;
  logic [1:0] a;
  bit b;
  covergroup cg_m;
    A: coverpoint a { bins zero = {0}; bins rest[] = {[1:3]}; }
    B: coverpoint b;
    AXB: cross A, B;
  endgroup
  covergroup cg_s with function sample(int f);
    F: coverpoint f { bins lo = {[0:9]}; bins hi[2] = {[10:13]}; ignore_bins skip = {11}; }
  endgroup
  covergroup cg_w;
    option.at_least = 2;
    A: coverpoint a { option.weight = 3; bins x = {1}; bins y = {2}; }
    B: coverpoint b { bins t = {1}; }
  endgroup
  cg_m m = new;
  cg_s s = new;
  cg_w w = new;
  int fails = 0;
  task check(string what, real got, real want);
    if (got < want - 0.01 || got > want + 0.01) begin
      $display("FAILED %s: %0.2f, expected %0.2f", what, got, want);
      fails++;
    end
  endtask
  initial begin
    check("empty", m.get_inst_coverage(), 0.0);
    // A: 2 of 4 bins, B: 2 of 2 automatic bins, AXB: 2 of 8
    a = 0; b = 0; m.sample();
    a = 2; b = 1; m.sample();
    check("m", m.get_inst_coverage(), (50.0 + 100.0 + 25.0) / 3);
    // hi[0] = {10,11}, hi[1] = {12,13}; 11 is ignored
    s.sample(5); s.sample(11); s.sample(12);
    check("s", s.get_coverage(), 200.0 / 3);
    // at_least 2: only x is covered (twice); A weighs 3, B 1
    a = 1; b = 1; w.sample();
    a = 1; b = 0; w.sample();
    check("w", w.get_inst_coverage(), 3 * 50.0 / 4);
    // stop: no sampling
    w.stop(); a = 2; w.sample(); w.sample();
    check("stop", w.get_inst_coverage(), 3 * 50.0 / 4);
    w.start(); w.sample(); w.sample();
    check("start", w.get_inst_coverage(), 3 * 100.0 / 4);
    if (fails == 0) $display("PASSED");
  end
endmodule
