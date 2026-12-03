// exit: 1
// Importing an enum type does not import its constants (IEEE 1800-2017 26.3).
package p;
  typedef enum { A, B } e_t;
endpackage

module test;
  import p::e_t;
  e_t x;
  initial begin
    x = B;
    $display("FAILED %0d", x);
  end
endmodule
