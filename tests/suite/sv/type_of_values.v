// type(e) (IEEE 1800-2017 6.23) of an array element, a struct member and a struct
// variable, resolved in the compiler: the declared type of that value, with its members.
module top;
  typedef struct { logic [5:0] f; int g; } s_t;
  s_t s;
  int arr [3];
  var type(arr[1]) a;
  var type(s.f) b;
  var type(s) c;
  initial begin
    c.g = 5;
    a = -1;
    b = '1;
    if ($bits(a) == 32 && a < 0 && $bits(b) == 6 && b == 63 && c.g == 5 && $typename(b) == "logic[5:0]" && $bits(c) == 38)
      $display("PASSED");
    else
      $display("FAILED %0d %0d %0d %0d %0d %s %0d", $bits(a), a, $bits(b), b, c.g, $typename(b), $bits(c));
  end
endmodule
