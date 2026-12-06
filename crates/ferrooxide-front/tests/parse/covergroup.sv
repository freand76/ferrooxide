// A covergroup becomes a class and a sampling function (lower/cover.rs)
module m;
  bit [1:0] a;
  covergroup cg(int lim) with function sample(bit b);
    option.at_least = 2;
    A: coverpoint a { bins lo = {[0:lim]}; bins hi[] = {3}; ignore_bins z = {2}; }
    B: coverpoint b;
    AB: cross A, B;
  endgroup
endmodule
