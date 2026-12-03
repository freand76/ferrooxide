// Constraints with array reductions and between elements of a rand array (IEEE 1800-2017
// 18.5.8.2): `a.sum()` is the sum of the elements, as wide as one (it wraps around).
class c;
  rand int a[5];
  rand bit [15:0] b[3];
  rand bit [7:0] x[4];
  constraint ca { a.sum() == 5; }
  constraint cb { b[1] == b[0]; b[2] == b[0] + 1; }
  constraint cx { 100 == x.sum(); foreach (x[i]) x[i] < 50; }
endclass

module t;
  c o = new;
  bit ok = 1;
  int s;
  initial begin
    repeat (20) begin
      if (o.randomize() != 1) ok = 0;
      if (o.a.sum() != 5) ok = 0;
      if (o.b[1] != o.b[0] || o.b[2] != 16'(o.b[0] + 1)) ok = 0;
      s = 0;
      foreach (o.x[i]) s += o.x[i];
      if (o.x.sum() != 100 || s % 256 != 100) ok = 0;
    end
    if (ok) $display("PASSED");
    else $display("FAILED");
  end
endmodule
