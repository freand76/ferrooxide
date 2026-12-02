// Array queries (IEEE 1800-2017 20.7) of any value with a declared type: subarrays of
// multi-dimensional arrays, members of structs, array properties of objects, elements of
// packed arrays, strings, and a variable declared after the parameter that asks; $bits
// and $typename of the same values.
module top;
  typedef struct packed { logic [3:0][1:0] f; byte b; } s_t;
  localparam int SZ = $size(c, 2);
  localparam int B = $bits(later);
  int c[2][3];
  logic [7:0] m [4:1][0:5];
  logic [0:3][7:0] pk;
  s_t s;
  s_t sa [2];
  string str = "hello";
  logic [3:0] later [2];
  int errors = 0;

  class C;
    logic [5:2] p [3];
    s_t ps;
    function int q();
      return $size(p) * 100 + $left(p, 2) * 10 + $right(p[0]);
    endfunction
  endclass

  C o = new;

  task check_s(input string got, input string want);
    if (got != want) begin
      $display("FAILED: $typename %s, want %s", got, want);
      errors++;
    end
  endtask

  task check(input int got, input int want, input string what);
    if (got !== want) begin
      $display("FAILED: %s: %0d, want %0d", what, got, want);
      errors++;
    end
  endtask

  initial begin
    check($size(c[1]), 3, "$size of a subarray");
    check($dimensions(c[1]), 2, "$dimensions of a subarray");
    check($unpacked_dimensions(c[1]), 1, "$unpacked_dimensions of a subarray");
    check($left(m[2]), 0, "$left of a subarray");
    check($right(m[2]), 5, "$right of a subarray");
    check($left(m[2][3]), 7, "$left of an element");
    check($size(m, 3), 8, "$size of the packed dimension");
    check(SZ, 3, "a parameter before the declaration");
    check($left(pk[1]), 7, "$left of a packed element");
    check($size(s.f), 4, "$size of a member");
    check($left(s.f, 2), 1, "$left of a member's second dimension");
    check($dimensions(s), 1, "$dimensions of a packed struct");
    check($size(s), 16, "$size of a packed struct");
    check($size(sa[1].f[2]), 2, "$size of a member of an element");
    check(o.q(), 352, "array property in a method");
    check($size(o.p), 3, "$size of an array property");
    check($left(o.p[1]), 5, "$left of a property's element");
    check($size(o.ps.f), 4, "$size of a member of a property");
    check($size(str), 5, "$size of a string");
    check($isunknown($left(c, 4)) ? 1 : 0, 1, "a dimension out of range");
    check($bits(c), 192, "$bits of an array");
    check($bits(m[2]), 48, "$bits of a subarray");
    check($bits(s.f), 8, "$bits of a member");
    check(B, 8, "$bits before the declaration");
    check_s($typename(c[1]), "int$[0:2]");
    check_s($typename(m), "logic[7:0]$[4:1][0:5]");
    check_s($typename(m[1][0]), "logic[7:0]");
    if (errors == 0) $display("PASSED");
  end
endmodule
