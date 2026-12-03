// randomize(null) (IEEE 1800-2017 18.11.1): no variable is random; the result says
// whether the constraints hold for the values as they are (soft ones aside).
class a;
  randc bit [7:0] x;
  rand bit [7:0] y;
  bit [7:0] v;
  constraint c1 { x < v; }
  constraint c2 { soft y == 3; }
  function int check(); return randomize(null); endfunction
endclass

module t;
  a obj = new;
  bit ok = 1;
  initial begin
    obj.x = 2; obj.v = 1; obj.y = 9;
    if (obj.randomize(null) != 0 || obj.x != 2 || obj.v != 1 || obj.y != 9) ok = 0;
    obj.v = 5;
    if (obj.randomize(null) != 1 || obj.x != 2 || obj.y != 9) ok = 0;
    if (obj.check() != 1) ok = 0;
    obj.c1.constraint_mode(0);
    obj.v = 0;
    if (obj.randomize(null) != 1) ok = 0;
    if (ok) $display("PASSED");
    else $display("FAILED");
  end
endmodule
