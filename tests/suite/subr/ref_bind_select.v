// ref arguments given selects with run-time indexes: the formal names the element or bits
// selected at the call (IEEE 1800-2017 13.5.2), so later changes of the index do not move
// it, and the caller sees each write while the task waits.
module t;
  typedef struct packed { logic [3:0] a; logic [3:0] b; } pair_t;
  int z[4];
  int m[2][3];
  logic [15:0] v;
  pair_t p[2];
  int i, j, errors;
  task automatic ti(ref int x); x = 1; #1 x = 2; endtask
  task automatic tb(ref logic x); x = 1; #1 x = 0; endtask
  task automatic tn(ref logic [3:0] x); x = 4'h5; #1 x = 4'ha; endtask
  task automatic tp(ref pair_t x); x.a = 3; #1 x.b = 4; endtask
  task automatic tw(ref int x); @(x) x = x + 100; endtask
  function automatic void inc(ref int x); x++; endfunction
  task automatic tv(ref int x, input int v); #v x = v; endtask
  initial begin
    i = 1;
    j = 2;
    v = 0;
    fork ti(z[i]); ti(m[i][j]); tb(v[i + 8]); tn(v[i*4 +: 4]); tp(p[i]); join_none
    #0;
    i = 0;
    j = 0;
    if (z[1] != 1 || m[1][2] != 1 || v != 16'h0250 || p[1] != 8'h30) begin
      $display("FAIL during: %0d %0d %h %h", z[1], m[1][2], v, p[1]);
      errors++;
    end
    #2;
    if (z[1] != 2 || z[0] != 0 || m[1][2] != 2 || m[0][0] != 0 || v != 16'h00a0 || p[1] != 8'h34 || p[0] != 0) begin
      $display("FAIL after: %p %0d %0d %h %h", z, m[1][2], m[0][0], v, p[1]);
      errors++;
    end
    // a wait on the formal waits on the element
    i = 3;
    fork tw(z[i]); join_none
    #1 z[3] = 7;
    #1 if (z[3] != 107) begin
      $display("FAIL wait: %0d", z[3]);
      errors++;
    end
    // a function call, a constant index
    inc(z[2]);
    inc(z[i - 1]);
    if (z[2] != 2) begin
      $display("FAIL inc: %0d", z[2]);
      errors++;
    end
    // calls of one place in processes started by a loop: each its own element
    z = '{default: 0};
    for (int k = 0; k < 4; k++) begin
      automatic int kk = k;
      fork tv(z[kk], kk + 1); join_none
    end
    #5 if (z[0] != 1 || z[1] != 2 || z[2] != 3 || z[3] != 4) begin
      $display("FAIL loop: %p", z);
      errors++;
    end
    if (errors == 0) $display("PASSED");
  end
endmodule
