// expected
// args: vpi_systf.c
// System tasks and functions defined by foreign code (IEEE 1800-2017 38.37,
// vpi_register_systf): the arguments of a call (string literals, values, signals the
// routine writes), integer, real, sized and time functions, compiletf and user data per
// call, the call's name, scope and line, a callback registered by a task.
module sub;
  integer k = 7;
  initial #1 $show("in sub", k);
endmodule
module top;
  integer n = 5;
  reg [11:0] v = 12'habc;
  real r = 3.0;
  string s = "text";
  sub u();
  initial begin
    $show("hello", n, v, v[3:0] + 1'b1, r, s, 1'b1);
    $incr(n);
    $incr(n);
    $display("n=%0d add=%0d half=%g mixed=%g", n, $add(n, 30), $half(r), $add(1, 2) + 0.5);
    $display("ones=%b width=%0d now=%0d", $ones, $bits($ones), $now);
    $watch(n);
    #2 n = 9;
    #3 $incr(n);
    #1 $display("now=%0d sum=%0d", $now, $add($add(1, 2), $add(3, 4)));
  end
endmodule
