// rand_mode() and constraint_mode() (IEEE 1800-2017 18.8, 18.9): a random variable whose
// mode is off keeps its value and its constraints still hold (a state variable); a
// constraint whose mode is off does not count. Modes of static members are shared.
class item;
  rand bit [7:0] x;
  rand bit [7:0] y;
  rand bit [7:0] a[2];
  constraint lo { x < 10; }
  constraint hi { x > 200; }
  constraint rel { y == x + 1; }
  constraint sft { soft y == 3; }
  function new; hi.constraint_mode(0); endfunction
  function int y_mode(); return y.rand_mode(); endfunction
endclass

class sub extends item;
  rand bit [7:0] z;
  constraint zc { z == 7; }
endclass

class shared;
  static rand bit [3:0] s;
  rand bit [3:0] t;
  static constraint sc { s == 5; }
endclass

module t;
  item it = new;
  sub sb = new;
  item ib;
  shared s1 = new, s2 = new;
  bit ok = 1;
  int r;
  initial begin
    // modes start on; the constructor turned `hi` off
    if (it.x.rand_mode() != 1 || it.lo.constraint_mode() != 1 || it.hi.constraint_mode() != 0) ok = 0;
    r = it.randomize();
    if (r != 1 || it.x >= 10 || it.y != it.x + 1) ok = 0;
    // x is a state variable: it keeps 4, y follows it
    it.x = 4;
    it.x.rand_mode(0);
    if (it.x.rand_mode() != 0 || it.y_mode() != 1) ok = 0;
    repeat (5) begin
      r = it.randomize();
      if (r != 1 || it.x != 4 || it.y != 5) ok = 0;
    end
    // a state variable that breaks a constraint: no solution, values kept
    it.x = 50;
    r = it.randomize();
    if (r != 0 || it.x != 50 || it.y != 5) ok = 0;
    it.x.rand_mode(1);
    // switch the constraints on x around
    it.lo.constraint_mode(0);
    it.hi.constraint_mode(1);
    r = it.randomize();
    if (r != 1 || it.x <= 200 || it.y != it.x + 1) ok = 0;
    // without `rel`, the soft constraint on y counts
    it.rel.constraint_mode(0);
    r = it.randomize();
    if (r != 1 || it.y != 3) ok = 0;
    // the whole object: no variable is random, no constraint counts
    it.x = 1; it.y = 2; it.a[0] = 3; it.a[1] = 4;
    it.rand_mode(0);
    it.constraint_mode(0);
    r = it.randomize();
    if (r != 1 || it.x != 1 || it.y != 2 || it.a[0] != 3 || it.a[1] != 4) ok = 0;
    if (it.a.rand_mode() != 0 || it.sft.constraint_mode() != 0) ok = 0;
    // through a base class handle: the derived class's members too
    ib = sb;
    sb.z = 1;
    ib.rand_mode(0);
    r = sb.randomize();
    if (sb.z != 1 || sb.z.rand_mode() != 0) ok = 0;
    ib.rand_mode(1);
    r = sb.randomize();
    if (r != 1 || sb.z != 7) ok = 0;
    // static members: one mode for all objects
    s1.s.rand_mode(0);
    if (s2.s.rand_mode() != 0 || s2.t.rand_mode() != 1) ok = 0;
    s1.s = 9;
    r = s2.randomize();
    if (r != 0 || shared::s != 9) ok = 0;
    s2.sc.constraint_mode(0);
    if (s1.sc.constraint_mode() != 0) ok = 0;
    r = s2.randomize();
    if (r != 1 || shared::s != 9) ok = 0;
    if (ok) $display("PASSED");
    else $display("FAILED");
  end
endmodule
