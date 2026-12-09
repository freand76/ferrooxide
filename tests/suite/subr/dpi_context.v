// expected
// args: dpi_context.c
// Context imports (IEEE 1800-2017 35.5.3, H.9): svGetScope is the instance the import
// is declared in, user data per scope, svGetScopeFromName, svSetScope.
module counter;
  import "DPI-C" context function int c_count();
  import "DPI-C" context function void c_where();
  import "DPI-C" context function int c_peek(input string name);
  import "DPI-C" context function int c_swap(input string name);
  int n;
  task bump();
    n = c_count();
  endtask
endmodule

module top;
  counter a();
  counter b();
  initial begin
    a.bump();
    a.bump();
    b.bump();
    a.c_where();
    b.c_where();
    $display("a %0d b %0d", a.n, b.n);
    $display("peek %0d %0d %0d", a.c_peek("top.a"), a.c_peek("top.b"), a.c_peek("top.nowhere"));
    $display("swap %0d", b.c_swap("top.a"));
  end
endmodule
