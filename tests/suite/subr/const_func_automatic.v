// Constant function calls of automatic functions (IEEE 1800-2017 13.4.3): each call
// starts afresh, also when the calls nest or repeat in one expression.
package p;
  typedef struct packed { int a; int b; } cfg_t;
  function automatic int clog2(bit [31:0] n);
    int r = 0;
    n = n - 1;
    while (n > 0) begin
      r++;
      n >>= 1;
    end
    return r;
  endfunction
  function automatic int wa(cfg_t c); return clog2(c.a); endfunction
  function automatic int wb(cfg_t c); return clog2(c.b) + wa(c); endfunction
  function automatic int fact(int n); return n <= 1 ? 1 : n * fact(n - 1); endfunction
endpackage

module m #(p::cfg_t C = '{a: 8, b: 32});
  import p::*;
  typedef logic [wa(C)-1:0] ta;
  typedef logic [wb(C)-1:0] tb;
  typedef struct packed { ta x; tb y; ta z; } s_t;
  s_t s;
  localparam int N = wa(C) + wb(C) + clog2(clog2(256)) + fact(5);
  bit ok = 1;
  initial begin
    if ($bits(ta) != 3) ok = 0;
    if ($bits(tb) != 8) ok = 0;
    if ($bits(s) != 14) ok = 0;
    if (N != 3 + 8 + 3 + 120) ok = 0;
  end
endmodule

module t;
  m #(p::cfg_t'{a: 8, b: 32}) u0 ();
  m #(p::cfg_t'{a: 4, b: 4}) u1 ();
  initial begin
    #1;
    if (u0.ok && !u1.ok && $bits(u1.s) == 2 + 4 + 2) $display("PASSED");
    else $display("FAILED %0d %0d %0d", u0.ok, u1.ok, $bits(u1.s));
  end
endmodule
