// A class named through a typedef of another class (`C::T`, IEEE 1800-2017 8.23): the
// typedef declared in the class, in a base class, through another typedef, and of a
// specialization of a parameterized class.
class item;
  int v = 1;
endclass

class box #(int N = 0);
  int n = N;
endclass

class holder;
  typedef item item_t;
  typedef item_t again_t;
  typedef box #(7) box7_t;
endclass

class sub extends holder;
endclass

module t;
  integer errors = 0;
  initial begin
    holder::item_t a = new;
    sub::item_t b = new;
    holder::again_t c = new;
    holder::box7_t d = new;
    item x;
    x = c;
    if (a.v != 1 || b.v != 1 || x.v != 1) begin $display("FAILED: item through a typedef"); errors++; end
    if (d.n != 7) begin $display("FAILED: specialization through a typedef: %0d", d.n); errors++; end
    if (errors == 0) $display("PASSED");
  end
endmodule
