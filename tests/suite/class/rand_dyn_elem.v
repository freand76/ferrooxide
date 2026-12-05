// Constraints on the elements of rand dynamic arrays and queues (IEEE 1800-2017 18.5.8.1):
// an element at a constant index, `foreach` over the array (its loop variable as the
// index, also of a neighbour), under `if`; sizes first, from linear constraints
// (`n == a.size() - 1`); in `with` too.
class B;
  rand byte fb[$];
  rand byte burst_len;
  constraint small { burst_len > 1 && burst_len < 10; }
  constraint first { fb[0] == burst_len; }
  constraint len { burst_len == fb.size() - 1; }
endclass
class S;
  rand bit [7:0] d[];
  rand int unsigned lim;
  constraint k {
    d.size() inside {[3:6]};
    lim inside {[10:20]};
    foreach (d[i]) {
      d[i] < lim;
      if (i > 0) d[i] > d[i - 1];
    }
  }
endclass
module t;
  B b = new;
  S s = new;
  int bad = 0;
  initial begin
    repeat (20) begin
      if (!b.randomize()) bad++;
      if (b.burst_len < 2 || b.burst_len > 9) bad++;
      if (b.fb.size() != b.burst_len + 1 || b.fb[0] != b.burst_len) bad++;
    end
    repeat (20) begin
      if (!s.randomize()) bad++;
      if (s.d.size() < 3 || s.d.size() > 6) bad++;
      foreach (s.d[i]) begin
        if (s.d[i] >= s.lim) bad++;
        if (i > 0 && s.d[i] <= s.d[i - 1]) bad++;
      end
    end
    if (!s.randomize() with { d.size() == 4; foreach (d[j]) d[j] != 0; d[3] == lim - 1; }) bad++;
    if (s.d.size() != 4 || s.d[0] == 0 || s.d[3] != s.lim - 1) bad++;
    if (bad == 0) $display("PASSED");
    else $display("FAILED: %0d", bad);
  end
endmodule
