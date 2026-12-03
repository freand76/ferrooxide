// Constraints on members of rand object properties (IEEE 1800-2017 18.5.9): the object's
// own constraints and those of the enclosing object hold together.
class a;
  rand bit [7:0] v;
  constraint own { v inside {[10:20]}; }
endclass

class b extends a;
  rand a sub;
  constraint c { sub.v < v; v < 100; }
  function new; sub = new; endfunction
endclass

class n;
  rand a sub;
  rand bit [7:0] w;
  constraint c { w == 3; }
endclass

module t;
  b x = new;
  n y = new;
  bit ok = 1;
  int r;
  initial begin
    repeat (20) begin
      r = x.randomize();
      if (r != 1 || x.sub.v < 10 || x.sub.v > 20 || x.v < 10 || x.v > 20 || x.sub.v >= x.v) ok = 0;
    end
    // a null rand handle is left alone
    r = y.randomize();
    if (r != 1 || y.w != 3 || y.sub != null) ok = 0;
    // with its rand_mode off, the object keeps its values
    x.sub.v = 15;
    x.sub.rand_mode(0);
    repeat (5) begin
      r = x.randomize();
      if (r != 1 || x.sub.v != 15 || x.v <= 15 || x.v > 20) ok = 0;
    end
    if (ok) $display("PASSED");
    else $display("FAILED");
  end
endmodule
