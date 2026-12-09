// Unpacked array results of methods (virtual or not, through a handle, `this` or the
// class name) and of recursive functions, assigned and compared (IEEE 1800-2017 13.4.1,
// 7.6, 7.4.3).
module top;
  typedef int arr_t[4];
  int fails = 0;

  class C;
    int base;
    virtual function arr_t g();
      arr_t a;
      foreach (a[i]) a[i] = base + i * 2;
      return a;
    endfunction
    function arr_t h();
      foreach (h[i]) h[i] = base + i;
    endfunction
    function arr_t twice();
      arr_t a = h();
      foreach (a[i]) a[i] *= 2;
      return a;
    endfunction
    function arr_t down(int n);
      if (n == 0) return h();
      down = down(n - 1);
      foreach (down[i]) down[i] -= 1;
    endfunction
    static function arr_t ones();
      foreach (ones[i]) ones[i] = 1;
    endfunction
  endclass

  class D extends C;
    virtual function arr_t g();
      arr_t a;
      foreach (a[i]) a[i] = -i;
      return a;
    endfunction
  endclass

  class E extends C;
  endclass

  function automatic arr_t rec(int n);
    arr_t a;
    if (n == 0) begin
      foreach (a[i]) a[i] = i;
      return a;
    end
    a = rec(n - 1);
    foreach (a[i]) a[i] += 10;
    return a;
  endfunction

  function automatic int sum(arr_t a);
    int s = 0;
    foreach (a[i]) s += a[i];
    return s;
  endfunction

  C c;
  D d;
  E e;
  arr_t r;
  initial begin
    c = new;
    c.base = 5;
    r = c.g();
    if (r != arr_t'{5, 7, 9, 11}) fails++;
    r = c.h();
    if (r != arr_t'{5, 6, 7, 8}) fails++;
    r = c.twice();
    if (r != arr_t'{10, 12, 14, 16}) fails++;
    if (c.down(3) != arr_t'{2, 3, 4, 5}) fails++;
    r = C::ones();
    if (r != arr_t'{1, 1, 1, 1}) fails++;
    d = new;
    c = d;
    r = c.g();
    if (r != arr_t'{0, -1, -2, -3}) fails++;
    e = new;
    e.base = 1;
    c = e;
    r = c.g();
    if (r != arr_t'{1, 3, 5, 7}) fails++;
    if (c.g() != r || !(c.g() == arr_t'{1, 3, 5, 7})) fails++;
    if (c.h() == c.g()) fails++;
    r = rec(2);
    if (r != arr_t'{20, 21, 22, 23}) fails++;
    if (rec(1) != arr_t'{10, 11, 12, 13}) fails++;
    if (sum(c.g()) != 16 || sum(rec(0)) != 6) fails++;
    if (fails == 0) $display("PASSED");
    else $display("FAILED %0d", fails);
  end
endmodule
