// A fixed-size array property as a whole (IEEE 1800-2017 7.12, 7.4.3): array methods,
// ordering methods, ==, %p, assignment from a queue, through a handle and in a method.
class c;
  int a[4] = '{4, 1, 3, 2};
  int b[4] = '{4, 1, 3, 2};
  int d[3:0];
  function int total(); return a.sum(); endfunction
  function void order(); a.sort; endfunction
endclass

module t;
  c o = new;
  int m[4] = '{1, 2, 3, 4};
  int q[$];
  string s;
  bit ok = 1;
  initial begin
    if (o.a.sum() != 10 || o.a.product() != 24 || o.total() != 10) ok = 0;
    if (o.a.xor() != (4 ^ 1 ^ 3 ^ 2)) ok = 0;
    q = o.a.min();
    if (q.size() != 1 || q[0] != 1) ok = 0;
    if (!(o.a == o.b) || o.a != o.b) ok = 0;
    o.order();
    if (o.a == o.b || !(o.a != o.b)) ok = 0;
    s = $sformatf("%p", o.a);
    if (s != $sformatf("%p", m)) ok = 0;
    o.b.rsort;
    if (o.b[0] != 4 || o.b[3] != 1) ok = 0;
    o.b.reverse;
    if (o.b[0] != 1 || o.b[3] != 4) ok = 0;
    o.b.shuffle;
    if (o.b.sum() != 10) ok = 0;
    // a descending range: elements left to right from the highest index
    q = '{5, 6, 7, 8};
    o.d = q;
    if (o.d[3] != 5 || o.d[0] != 8 || o.d.sum() != 26) ok = 0;
    q = o.a.find(x) with (x > 2);
    if (q.size() != 2) ok = 0;
    if (ok) $display("PASSED");
    else $display("FAILED");
  end
endmodule
