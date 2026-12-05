// Soft constraints that conflict (IEEE 1800-2017 18.5.14.1): the one of higher priority
// holds (a derived class's over a base class's, a later one over an earlier one in a
// class, `with` over the class's); a soft constraint that conflicts with none still holds,
// and a hard one wins over all of them.
class Base;
  rand bit [7:0] a, b, c;
  constraint d1 { soft a == 1; }
  constraint d2 { soft b == 10; soft b == 20; }
  constraint d3 { soft c == 7; }
endclass
class Derived extends Base;
  constraint e1 { soft a == 2; }
endclass
class Hard extends Base;
  constraint h { a > 100; }
endclass
module t;
  Derived d = new;
  Hard h = new;
  int bad = 0;
  initial begin
    repeat (5) begin
      if (!d.randomize()) bad++;
      if (d.a != 2 || d.b != 20 || d.c != 7) bad++;
      if (!d.randomize() with { soft a == 3; }) bad++;
      if (d.a != 3 || d.b != 20 || d.c != 7) bad++;
      if (!h.randomize()) bad++;
      if (h.a <= 100 || h.b != 20 || h.c != 7) bad++;
    end
    if (bad == 0) $display("PASSED");
    else $display("FAILED: %0d", bad);
  end
endmodule
