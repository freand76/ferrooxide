// Covergroups in a class (embedded, IEEE 1800-2017 19.4), in a package and
// in an interface, with arguments, a sampling event, and the type coverage
// over instances (19.11.3).
package p;
  covergroup cg_p(int lim) with function sample(int v);
    V: coverpoint v { bins small = {[0:lim]}; bins big = {[lim+1:100]}; }
  endgroup
endpackage

interface ifc(input logic clk);
  logic [3:0] d;
  covergroup cg_i @(posedge clk);
    D: coverpoint d { bins even = {0, 2, 4}; bins odd = {1, 3, 5}; }
  endgroup
  cg_i inst[2];
  initial foreach (inst[i]) inst[i] = new();
endinterface

class Mon;
  int v;
  bit en;
  covergroup cv;
    V: coverpoint v iff (en) { bins one = {1}; bins two = {2}; bins three = {3}; bins four = {4}; }
  endgroup
  function new();
    cv = new();
  endfunction
  function void put(int x);
    v = x;
    cv.sample();
  endfunction
endclass

module top;
  import p::*;
  logic clk = 0;
  ifc u(clk);
  always #5 clk = ~clk;
  int fails = 0;
  task check(string what, real got, real want);
    if (got < want - 0.01 || got > want + 0.01) begin
      $display("FAILED %s: %0.2f, expected %0.2f", what, got, want);
      fails++;
    end
  endtask
  initial begin
    cg_p a = new(10), b = new(50);
    Mon m1 = new, m2 = new;
    a.sample(20);
    b.sample(20);
    b.sample(60);
    check("a", a.get_inst_coverage(), 50.0);
    check("b", b.get_inst_coverage(), 100.0);
    // the type: the average of the instances
    check("type", a.get_coverage(), 75.0);
    m1.put(1);
    m1.en = 1;
    m1.put(2);
    m1.put(3);
    m2.en = 1;
    m2.put(4);
    check("m1", m1.cv.get_inst_coverage(), 50.0);
    check("m2", m2.cv.get_inst_coverage(), 25.0);
    check("mon type", m1.cv.get_coverage(), 37.5);
    // sampled at the edges at 5 and 15
    u.d = 2;
    #10 u.d = 3;
    #7;
    check("ifc", u.inst[0].get_inst_coverage(), 100.0);
    check("ifc type", u.inst[1].get_coverage(), 100.0);
    if (fails == 0) $display("PASSED");
    $finish;
  end
endmodule
