// A ref argument given a whole variable is a reference to it (IEEE 1800-2017 13.5.2): other
// processes see the subroutine's writes during the call, the subroutine sees theirs, and a
// body that names the variable itself sees the same storage.
module t;
  typedef struct packed { logic [3:0] a; logic [3:0] b; } pair_t;
  int g, h, seen, errors;
  pair_t p;

  task automatic slow(ref int x, output int got);
    x = 1;
    #10 got = x;  // (written by the other process at 5)
    x = 2;
  endtask

  function automatic void named(ref int x);
    x = 5;
    if (g != 5) begin $display("FAIL named: g %0d", g); errors++; end
  endfunction

  // a static task: each call names its own actual
  task bump(ref int x);
    x++;
  endtask

  task automatic swap(ref pair_t q);
    q = {q.b, q.a};
  endtask

  initial begin
    fork
      slow(g, seen);
      begin
        #5;
        if (g != 1) begin $display("FAIL during the call: g %0d", g); errors++; end
        g = 7;
      end
    join
    if (seen != 7) begin $display("FAIL the task did not see the write: %0d", seen); errors++; end
    if (g != 2) begin $display("FAIL after the call: g %0d", g); errors++; end
    named(g);
    h = 10;
    bump(g);
    bump(h);
    if (g != 6 || h != 11) begin $display("FAIL static task: %0d %0d", g, h); errors++; end
    p = 8'h12;
    swap(p);
    if (p != 8'h21) begin $display("FAIL struct: %h", p); errors++; end
    bump(t.h);
    if (h != 12) begin $display("FAIL hierarchical: %0d", h); errors++; end
    if (errors == 0) $display("PASSED");
  end
endmodule
