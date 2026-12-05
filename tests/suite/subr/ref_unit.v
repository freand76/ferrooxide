// ref arguments of class methods (shared subroutines, compiled once): the formal refers to
// the actual (IEEE 1800-2017 13.5.2) whether it is a variable, a select of one or a queue
// element, so the caller and other processes see each write while the task waits.
module t;
  class c;
    int p;
    task bump(ref int x, input int d); x = x + 1; #d x = x + 10; endtask
    task setb(ref logic [3:0] x); x = 4'h5; #1 x = 4'ha; endtask
    task sneg(ref int x); x = -5; #1 if (x < 0) x = x * 2; endtask
    task pass(ref int x); bump(x, 1); endtask
    function void inc(ref int x); x++; endfunction
    function int down(ref int x, input int n);
      int mine;
      x++;
      if (n > 0) void'(down(mine, n - 1));
      return mine;
    endfunction
  endclass
  int g, z[4], q[$], seen;
  logic [15:0] v;
  int i, errors;
  // (wakes on each write through a reference to g)
  always @(g) seen++;
  initial begin
    c o = new;
    q = '{1, 2, 3};
    v = 0;
    i = 1;
    fork o.bump(g, 2); o.bump(z[i], 2); o.setb(v[i*4 +: 4]); o.bump(q[i], 2); join_none
    #0 i = 0;
    if (g != 1 || z[1] != 1 || v != 16'h0050 || q[1] != 3) begin
      $display("FAIL during: %0d %0d %h %p", g, z[1], v, q);
      errors++;
    end
    // (the reference follows its element)
    q.push_front(0);
    #3;
    if (g != 11 || z[1] != 11 || v != 16'h00a0 || q[2] != 13 || q[1] != 1 || seen != 2) begin
      $display("FAIL after: %0d %0d %h %p %0d", g, z[1], v, q, seen);
      errors++;
    end
    // a signed formal; a reference passed on
    o.sneg(g);
    if (g != -10) begin
      $display("FAIL signed: %0d", g);
      errors++;
    end
    g = 0;
    fork o.pass(g); join_none
    #0 if (g != 1) begin
      $display("FAIL pass during: %0d", g);
      errors++;
    end
    #2 if (g != 11) begin
      $display("FAIL pass: %0d", g);
      errors++;
    end
    // functions; a property and a recursive call's own variable (copied in and out)
    o.inc(g);
    o.inc(z[3]);
    o.inc(o.p);
    if (g != 12 || z[3] != 1 || o.p != 1) begin
      $display("FAIL inc: %0d %0d %0d", g, z[3], o.p);
      errors++;
    end
    if (o.down(g, 3) != 1 || g != 13) begin
      $display("FAIL down: %0d", g);
      errors++;
    end
    if (errors == 0) $display("PASSED");
  end
endmodule
