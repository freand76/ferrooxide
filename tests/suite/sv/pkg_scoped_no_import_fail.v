// exit: 1
// `p::a` names a of package p without importing p's other names (IEEE 1800-2017
// 26.3).
package p;
  int a = 1;
  int b = 2;
endpackage

module test;
  initial $display("FAILED %0d", p::a + b);
endmodule
