// Constant function calls (IEEE 1800-2017 13.4.3) repeated with the same arguments:
// each gives the value of its own call, by argument value, sign and width, and by the
// parameters of the instance whose function it calls.
package p;
  function automatic int w(int n); return n + 1; endfunction
  function automatic int sx(logic [7:0] v); return v; endfunction
  function automatic int neg(int v); return v < 0; endfunction
endpackage

module m #(parameter int K = 1);
  function automatic int scale(int n); return n * K; endfunction
  typedef logic [scale(2)-1:0] t;
  t v;
  localparam int A = scale(3);
  localparam int B = scale(3);
endmodule

module t;
  import p::*;
  localparam int N = 3;
  localparam int M = 3;
  localparam logic signed [3:0] S = -1;
  localparam logic [3:0] U = 4'hf;
  typedef logic [w(N)-1:0] ta;
  typedef logic [w(M)-1:0] tb;
  typedef logic [w(4)-1:0] tc;
  m #(1) u1 ();
  m #(5) u5 ();
  bit ok = 1;
  initial begin
    if ($bits(ta) != 4 || $bits(tb) != 4 || $bits(tc) != 5) ok = 0;
    // a signed parameter sign-extends to the port, an unsigned one does not
    if (sx(S) != 255 || sx(U) != 15 || sx(4'shf) != 255 || sx(4'hf) != 15) ok = 0;
    if (neg(S) != 1 || neg(U) != 0) ok = 0;
    if ($bits(u1.v) != 2 || $bits(u5.v) != 10) ok = 0;
    if (u1.A != 3 || u1.B != 3 || u5.A != 15 || u5.B != 15) ok = 0;
    if (ok) $display("PASSED");
    else $display("FAILED");
  end
endmodule
