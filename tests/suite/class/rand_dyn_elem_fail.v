// exit: 1
// A constraint on an element of a rand dynamic array at an index that is not constant,
// outside a foreach over it, is not supported yet: rejected, not ignored.
class C;
  rand byte d[];
  rand int k;
  constraint c { d.size() == 2; k inside {[0:1]}; d[k] == 3; }
endclass
module t;
  C c = new;
  initial void'(c.randomize());
endmodule
