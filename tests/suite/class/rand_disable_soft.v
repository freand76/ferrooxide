// disable soft (IEEE 1800-2017 18.5.14.2): the soft constraints of lower priority that
// name the variable are discarded; those of higher priority (later in the class, in a
// derived class, in `with`) stay. Under a condition, it discards them when that holds.
class a;
  rand bit [7:0] b;
  rand bit [7:0] c;
  bit off;
  constraint c1 { soft b > 4; soft b < 12; soft c == 9; }
  constraint c2 { disable soft b; }
  constraint c3 { soft b == 20; }
endclass

class d extends a;
  constraint c4 { soft b == 30; }
  constraint c5 { disable soft b; }
endclass

class e;
  rand bit [7:0] b;
  bit off;
  constraint c1 { soft b == 7; }
  constraint c2 { if (off) disable soft b; }
  constraint c3 { b < 50; }
endclass

module t;
  a x = new;
  d y = new;
  e z = new;
  bit ok = 1;
  int r;
  initial begin
    repeat (5) begin
      // c3 stays: b is 20; the soft constraint on c stays
      r = x.randomize();
      if (r != 1 || x.b != 20 || x.c != 9) ok = 0;
      // c5 discards every soft constraint on b before it, a `with` one is later
      r = y.randomize();
      if (r != 1 || y.c != 9) ok = 0;
      r = y.randomize() with { soft b == 40; };
      if (r != 1 || y.b != 40) ok = 0;
      // without c2, c1's constraints on b count again (they conflict with c3's)
      x.c2.constraint_mode(0);
      r = x.randomize();
      if (r != 1) ok = 0;
      x.c2.constraint_mode(1);
      // a condition
      z.off = 0;
      r = z.randomize();
      if (r != 1 || z.b != 7) ok = 0;
      z.off = 1;
      r = z.randomize();
      if (r != 1 || z.b >= 50) ok = 0;
    end
    // (with b's soft constraints all gone, b is seldom 7)
    if (z.b == 7) begin
      r = z.randomize();
      if (z.b == 7) ok = 0;
    end
    if (ok) $display("PASSED");
    else $display("FAILED");
  end
endmodule
