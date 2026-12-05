// a class method task that waits on its ref arguments (IEEE 1800-2017 13.5.2): the wait
// ends on a write to the actual, by any process, whether the actual is a variable, a
// select of one or a queue element; writes to other bits of the variable are no event.
module t;
  class c;
    int log[$];
    task upto(ref int x, input int n);
      wait (x == n);
      log.push_back(n);
    endtask
    task change(ref logic [3:0] x);
      @(x);
      log.push_back(x);
    endtask
    task rise(ref logic x, input int tag);
      @(posedge x);
      log.push_back(tag);
    endtask
    // (a reference and a plain signal in one event control)
    task either(ref int x, ref logic k);
      @(x or posedge k);
      log.push_back(100 + x);
    endtask
    // (waits, then writes through the reference: the other waiter sees it)
    task relay(ref int a, ref int b);
      wait (a != 0);
      b = a * 2;
    endtask
  endclass
  int g, q[$];
  logic [7:0] v;
  logic clk;
  int errors;
  task check(int got, int want, string what);
    if (got !== want) begin
      $display("FAIL %s: %0d, not %0d", what, got, want);
      errors++;
    end
  endtask
  initial begin
    c o = new;
    int aq[$];
    g = 0;
    v = 0;
    clk = 0;
    q = '{0, 0, 0};
    fork
      o.upto(g, 3);
      o.change(v[5:2]);
      o.rise(v[0], 7);
      o.upto(q[1], 9);
    join_none
    #1 g = 1;
    v[7:6] = 2'b11;  // (not the referred bits)
    v[1] = 1;        // (not the referred bit)
    #1 check(o.log.size(), 0, "early");
    g = 3;
    #1 check(o.log.size(), 1, "g");
    check(o.log[0], 3, "g value");
    v[3] = 1;
    #1 check(o.log.size(), 2, "select");
    check(o.log[1], 2, "select value");
    v[0] = 1;
    #1 check(o.log.size(), 3, "edge");
    check(o.log[2], 7, "edge value");
    q.push_front(5);  // (the reference follows its element, now q[2])
    q[1] = 9;
    #1 check(o.log.size(), 3, "other element");
    q[2] = 9;
    #1 check(o.log.size(), 4, "element");
    // a reference and a signal; then the same with the signal's edge
    o.log.delete();
    fork o.either(g, clk); join_none
    #1 g = 4;
    #1 check(o.log.size(), 1, "either ref");
    fork o.either(g, clk); join_none
    #1 clk = 1;
    #1 check(o.log.size(), 2, "either clk");
    check(o.log[1], 104, "either clk value");
    // two waiting calls, one writing through its reference what the other waits on
    o.log.delete();
    g = 0;
    aq = '{0};
    fork o.upto(aq[0], 8); o.relay(g, aq[0]); join_none
    #1 g = 4;
    #1 check(o.log.size(), 1, "relay");
    check(aq[0], 8, "relay value");
    if (errors == 0) $display("PASSED");
  end
endmodule
