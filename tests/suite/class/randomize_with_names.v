// Names in `obj.randomize(...) with` (IEEE 1800-2017 18.7): the object's members come
// first, before the caller's locals and the calling class's members; `local::x` is the
// caller's x; with an identifier list (18.7.1) only the names listed are the object's.
// Also for an object whose class is given by a type parameter.
class Item;
  rand bit [7:0] x, y;
  bit [7:0] lim = 50;
  function bit [7:0] half();
    return lim / 2;
  endfunction
endclass

class User #(type T = Item);
  bit [7:0] x = 200;
  bit [7:0] lim = 7;
  T it = new;
  function int run(bit [7:0] y);
    // x and y: the item's; local::y: the argument
    return it.randomize() with { x == local::y + 1; y == half(); };
  endfunction
  function int listed();
    // only x is the item's: lim is this class's
    return it.randomize(x) with (x) { x == lim; };
  endfunction
endclass

module t;
  bit [7:0] x = 9;
  integer errors = 0;
  task check(input integer line, input [63:0] got, input [63:0] want);
    if (got !== want) begin
      $display("FAILED line %0d: got %0d want %0d", line, got, want);
      errors = errors + 1;
    end
  endtask

  initial begin
    User u = new;
    Item i = new;
    check(`__LINE__, u.run(3), 1);
    check(`__LINE__, u.it.x, 4);
    check(`__LINE__, u.it.y, 25);
    check(`__LINE__, u.listed(), 1);
    check(`__LINE__, u.it.x, 7);
    check(`__LINE__, u.it.y, 25);
    check(`__LINE__, i.randomize() with { x == local::x; y < x; }, 1);
    check(`__LINE__, i.x, 9);
    check(`__LINE__, i.y < 9, 1);
    if (errors == 0) $display("PASSED");
  end
endmodule
