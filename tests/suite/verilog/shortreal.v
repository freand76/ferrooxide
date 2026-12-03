// expected
// shortreal variables, arguments, results and array elements hold a single precision value
// (IEEE 1800-2017 6.12: the C float); arithmetic on them is done as real.
module test;
  typedef shortreal sr_t;
  shortreal x, a[2];
  sr_t t;
  real y;
  function shortreal half(input shortreal v);
    half = v / 2;
  endfunction
  initial begin
    x = 0.1;
    y = x;
    a[1] = half(x);
    t = 1.0 / 3;
    $display("%.20f %.20f %.20f", x, y, a[1]);
    $display("%g %0d %.20f", half(3.0), half(5) > 2.4, t);
    $display("%0d", x == 0.1);
  end
endmodule
