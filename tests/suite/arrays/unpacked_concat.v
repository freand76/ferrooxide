// Unpacked array concatenation (IEEE 1800-2017 10.10.1): elements and the elements of
// arrays, left to right, as an initializer, in an assignment, of a class property.
class c;
  int t[4] = {7, 8, 9, 10};
endclass

module t;
  int a[5] = {1, 2, 3, 4, 5};
  int b[5];
  int d[2] = {20, 30};
  int r[3:0];
  c o = new;
  bit ok = 1;
  initial begin
    b = {5, 4, 3, 2, 1};
    if (a[0] != 1 || a[4] != 5 || b[0] != 5 || b[4] != 1) ok = 0;
    b = {d, 9, d};
    if (b[0] != 20 || b[1] != 30 || b[2] != 9 || b[3] != 20 || b[4] != 30) ok = 0;
    // (a descending range: the first element is the leftmost, r[3])
    r = {1, 2, 3, 4};
    if (r[3] != 1 || r[0] != 4) ok = 0;
    if (o.t[0] != 7 || o.t[3] != 10 || o.t.sum() != 34) ok = 0;
    if (ok) $display("PASSED");
    else $display("FAILED");
  end
endmodule
