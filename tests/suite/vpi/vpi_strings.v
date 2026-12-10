// expected
// args: vpi_strings.c
// String variables written through VPI (vpiStringVal): an input port, a variable and a
// const one (VPI is not bound by `const`), at once and after a delay; a process waiting
// on a written string wakes.
module top(input string sin);
  var string sv = "TESTING_VAR";
  const string sc = "TESTING_CONST";
  always @(sin) $display("%0t: sin is '%s'", $time, sin);
  import "DPI-C" context function void probe();
  initial begin
    #1 probe();
    #1 $display("sin='%s' sv='%s' sc='%s'", sin, sv, sc);
    #2 $display("sv='%s'", sv);
  end
endmodule
