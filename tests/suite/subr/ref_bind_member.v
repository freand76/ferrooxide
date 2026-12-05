// ref arguments given struct members: the formal names the member selected at the call
// (IEEE 1800-2017 13.5.2), so the caller sees each write while the task waits and later
// changes of an index do not move it.
module t;
  typedef struct packed { logic [3:0] a; logic [7:0] b; } ps_t;
  typedef struct { int a; logic [7:0] b; } us_t;
  typedef struct packed { ps_t in; logic [1:0] c; } nest_t;
  ps_t s;
  ps_t ps[3];
  us_t u;
  us_t ua[2];
  nest_t n;
  int i, errors;
  task automatic t8(ref logic [7:0] x); x = 1; #1 x = 2; endtask
  task automatic ti(ref int x); x = -1; #1 if (x < 0) x = 2; endtask
  task automatic tp(ref ps_t x); x.a = 3; #1 x.b = 4; endtask
  task automatic tw(ref int x); @(x) x = x + 100; endtask
  function automatic void inc(ref int x); x++; endfunction
  initial begin
    i = 1;
    fork t8(s.b); t8(ps[i].b); ti(u.a); ti(ua[i].a); tp(n.in); join_none
    #0 i = 0;
    if (s.b != 1 || ps[1].b != 1 || u.a != -1 || ua[1].a != -1 || n.in != 12'h300) begin
      $display("FAIL during: %0d %0d %0d %0d %h", s.b, ps[1].b, u.a, ua[1].a, n.in);
      errors++;
    end
    #2;
    if (s.b != 2 || ps[1].b != 2 || ps[0] != 0 || u.a != 2 || ua[1].a != 2 || ua[0].a != 0 || n != 14'h0c10) begin
      $display("FAIL after: %0d %0d %0d %0d %0d %0d %h", s.b, ps[1].b, ps[0], u.a, ua[1].a, ua[0].a, n);
      errors++;
    end
    // a wait on the formal waits on the member
    i = 0;
    fork tw(ua[i].a); join_none
    #1 i = 1;
    ua[0].a = 7;
    #1 if (ua[0].a != 107 || ua[1].a != 2) begin
      $display("FAIL wait: %0d %0d", ua[0].a, ua[1].a);
      errors++;
    end
    inc(u.a);
    inc(ua[i].a);
    if (u.a != 3 || ua[1].a != 3) begin
      $display("FAIL inc: %0d %0d", u.a, ua[1].a);
      errors++;
    end
    if (errors == 0) $display("PASSED");
  end
endmodule
