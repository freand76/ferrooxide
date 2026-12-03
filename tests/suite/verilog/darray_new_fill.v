// expected
// new[n](a): the initializer is an array (IEEE 1800-2017 7.5.1); its elements are copied
// as far as there are new ones, the others get the default value.
module test;
  int f[3] = '{1, 2, 3};
  int d[], e[];
  int q[$] = {4, 5};
  initial begin
    d = '{7, 7, 7, 7};
    e = new[3](d);
    $display("%0d %0d %0d %0d", d[0], d[3], e.size(), e[2]);
    e = new[5]('{1, 2});
    $display("%0d %0d %0d", e[1], e[2], e.size());
    e = new[4](f);
    $display("%p", e);
    e = new[1](q);
    $display("%p", e);
  end
endmodule
