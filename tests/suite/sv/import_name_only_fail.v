// exit: 1
// `import p::a;` imports the name a only, not the package's other names (IEEE
// 1800-2017 26.3).
package p;
  int a = 1;
  int b = 2;
endpackage

module test;
  import p::a;
  initial $display("FAILED %0d", a + b);
endmodule
