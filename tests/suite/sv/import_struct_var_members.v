// Members of a packed struct variable imported by name (`import p::w;`): the variable's
// type is the package's, not visible in the module (IEEE 1800-2017 26.3).
package p;
  typedef struct packed { bit [7:0] high; bit [7:0] low; } word_t;
  word_t w;
endpackage

module test;
  import p::w;
  initial begin
    w = 16'haa55;
    w.low = 8'h66;
    if (w != 16'haa66 || w.high != 8'haa || $bits(w.low) != 8)
      $display("FAILED %h", w);
    else
      $display("PASSED");
  end
endmodule
