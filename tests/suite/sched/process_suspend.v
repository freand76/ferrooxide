// process::suspend and resume (IEEE 1800-2017 9.7): a suspended process does not run
// until it is resumed; then a delay that has passed, a wait condition that holds or an
// event that comes after the resume lets it continue.
module top;
  process ps, pd, pe, pw;
  event e;
  int x;
  int t_self, t_delay, t_late, t_ev, t_wait;
  int errors;

  // suspends itself
  initial begin
    ps = process::self();
    #1 ps.suspend();
    t_self = $time;
  end

  // a delay that ends while it is suspended: it continues at the resume
  initial begin
    pd = process::self();
    #10 t_delay = $time;
    // a delay that is still running at the resume: it continues when it ends
    #20 t_late = $time;
  end

  // an event while it is suspended is missed; the next one wakes it
  initial begin
    pe = process::self();
    @e t_ev = $time;
  end

  // a wait condition that became true while it was suspended
  initial begin
    pw = process::self();
    wait (x == 1) t_wait = $time;
  end

  initial begin
    #2;
    if (ps.status() != process::SUSPENDED) begin $display("FAIL self status %s", ps.status().name()); errors++; end
    pd.suspend();
    pe.suspend();
    pw.suspend();
    if (pd.status() != process::SUSPENDED) begin $display("FAIL delay status"); errors++; end
    #3 ->e;
    x = 1;
    #10;
    if (t_delay != 0 || t_ev != 0 || t_wait != 0) begin
      $display("FAIL ran while suspended: %0d %0d %0d", t_delay, t_ev, t_wait); errors++;
    end
    // (time 15)
    pd.resume();
    pe.resume();
    pw.resume();
    ps.resume();
    ps.resume();  // not suspended any more: nothing happens
    #0;
    if (t_delay != 15) begin $display("FAIL delay %0d", t_delay); errors++; end
    if (t_wait != 15) begin $display("FAIL wait %0d", t_wait); errors++; end
    if (t_self != 15) begin $display("FAIL self %0d", t_self); errors++; end
    if (t_ev != 0) begin $display("FAIL event before the resume woke it"); errors++; end
    if (pe.status() != process::WAITING) begin $display("FAIL event status %s", pe.status().name()); errors++; end
    #5 ->e;
    #0;
    if (t_ev != 20) begin $display("FAIL event %0d", t_ev); errors++; end
    // suspended and resumed while the second delay runs (ends at 35)
    pd.suspend();
    #5 pd.resume();
    #20;
    if (t_late != 35) begin $display("FAIL late delay %0d", t_late); errors++; end
    if (pd.status() != process::FINISHED) begin $display("FAIL finished status"); errors++; end
    if (errors == 0) $display("PASSED");
  end
endmodule
