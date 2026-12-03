// `P::x` of a package's variables, functions and tasks, also through a package that
// exports them (IEEE 1800-2017 26.3, 26.6): a function called without parentheses, a
// queue method of a variable exported by another package.
package o;
  int v = 5;
  int q[$] = '{1, 2};
  int n = 0;
  function int f; return 7; endfunction
  task t; n++; endtask
endpackage

package p;
  import o::v, o::f, o::t, o::q;
  export o::v, o::f, o::t, o::q;
endpackage

module test;
  initial begin
    if (o::f != 7 || o::f() != 7 || p::f != 7 || p::v != 5) $display("FAILED read");
    p::v = 6;
    p::q.push_back(3);
    o::t;
    p::t();
    if (o::v != 6 || p::q.size() != 3 || o::q[2] != 3 || o::n != 2)
      $display("FAILED %0d %0d %0d", o::v, p::q.size(), o::n);
    else
      $display("PASSED");
  end
endmodule
