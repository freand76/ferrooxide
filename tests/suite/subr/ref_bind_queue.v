// ref arguments given elements of queues and dynamic arrays: the formal names the element
// (IEEE 1800-2017 13.5.2) and follows it while it stays in the queue; an element removed
// from the queue keeps its value for the reference (7.10.3).
module t;
  int q[$], d[], r[$], s[$];
  string sq[$];
  int i, errors;
  task automatic hold(ref int x, input int t, input int v); #t x = v; endtask
  task automatic both(ref int x, output int early, output int late); #2 early = x; x = 50; late = x; endtask
  task automatic ts(ref string x); #1 x = {x, "!"}; endtask
  task automatic tw(ref int x); @(x) x = x + 100; endtask
  task automatic tv(ref int x, input int v); #v x = v; endtask
  function automatic void inc(ref int x); x++; endfunction
  int early, late;
  initial begin
    q = '{1, 2, 3};
    i = 1;
    // the element moves when one goes in front of it
    fork hold(q[i], 1, 20); join_none
    #0 q.push_front(0);
    i = 0;
    #2 if (q.size() != 4 || q[2] != 20 || q[1] != 1) begin
      $display("FAIL push_front: %p", q);
      errors++;
    end
    // a removed element keeps its value for the reference
    r = '{7, 8, 9};
    fork both(r[1], early, late); join_none
    #1 r.delete(1);
    #2 if (early != 8 || late != 50 || r.size() != 2 || r[0] != 7 || r[1] != 9) begin
      $display("FAIL removed: %0d %0d %p", early, late, r);
      errors++;
    end
    // the element follows a reordering
    s = '{3, 1, 2};
    fork hold(s[0], 1, 30); join_none
    #0 s.sort();
    #2 if (s[0] != 1 || s[1] != 2 || s[2] != 30) begin
      $display("FAIL sort: %p", s);
      errors++;
    end
    // a dynamic array, a string element, a function
    d = new[3];
    sq = '{"a", "b"};
    fork hold(d[2], 1, 5); ts(sq[1]); join_none
    inc(d[0]);
    #2 if (d[2] != 5 || d[0] != 1 || sq[1] != "b!") begin
      $display("FAIL kinds: %p %p", d, sq);
      errors++;
    end
    // a wait on the formal waits on the element
    fork tw(q[3]); join_none
    #1 q[3] = 4;
    #1 if (q[3] != 104) begin
      $display("FAIL wait: %p", q);
      errors++;
    end
    // calls of one place from a loop: each its own element
    q = '{0, 0, 0, 0};
    for (int k = 0; k < 4; k++) begin
      automatic int kk = k;
      fork tv(q[kk], kk + 1); join_none
    end
    #5 if (q[0] != 1 || q[1] != 2 || q[2] != 3 || q[3] != 4) begin
      $display("FAIL loop: %p", q);
      errors++;
    end
    if (errors == 0) $display("PASSED");
  end
endmodule
