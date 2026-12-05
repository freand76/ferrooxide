// ref arguments of a waiting task given whole variables of several kinds: the caller sees
// each write as it happens (IEEE 1800-2017 13.5.2), before the task returns.
module t;
  class C; int v; endclass
  typedef struct packed { logic [3:0] a; logic [3:0] b; } pair_t;
  typedef enum {A, B, X} e_t;
  int q[$], d[];
  string s;
  real r;
  C h;
  pair_t p;
  e_t e;
  int errors;
  task automatic tq(ref int x[$]); x.push_back(3); #1 x.push_back(4); endtask
  task automatic ts(ref string x); x = {x, "b"}; #1 x = {x, "c"}; endtask
  task automatic tr(ref real x); x = x + 0.5; #1 x = x * 2; endtask
  task automatic th(ref C x); x = new; #1 x.v = 9; endtask
  task automatic td(ref int x[]); x = new[3]; #1 x[2] = 7; endtask
  task automatic tp(ref pair_t x); x.a = 1; #1 x.b = 2; endtask
  task automatic te(ref e_t x); x = B; #1 x = X; endtask
  initial begin
    s = "a";
    r = 1.0;
    p = 0;
    fork tq(q); ts(s); tr(r); th(h); td(d); tp(p); te(e); join_none
    #0;
    if (q.size() != 1 || s != "ab" || r != 1.5 || h == null || d.size() != 3 || p != 8'h10 || e != B) begin
      $display("FAIL during: %p %s %f %0d %0d %h %s", q, s, r, h != null, d.size(), p, e.name());
      errors++;
    end
    #2;
    if (q.size() != 2 || q[1] != 4 || s != "abc" || r != 3.0 || h.v != 9 || d[2] != 7 || p != 8'h12 || e != X) begin
      $display("FAIL after: %p %s %f %0d %0d %h %s", q, s, r, h.v, d[2], p, e.name());
      errors++;
    end
    if (errors == 0) $display("PASSED");
  end
endmodule
