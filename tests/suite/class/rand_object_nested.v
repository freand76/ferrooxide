// The variables and constraints of rand member objects are solved together with
// the object randomized (IEEE 1800-2017 18.5.9), at any depth; pre_randomize() and
// post_randomize() run on the member objects (18.6.2), rand_mode() of a handle
// (18.8) and constraint_mode() of a member's constraint (18.9) are kept.
class Field;
  rand bit [31:0] value;
  local int unsigned size;
  int unsigned desired, pre_n, post_n;
  constraint fits { value < (32'h1 << size); }
  function new(int unsigned s); size = s; endfunction
  function void pre_randomize(); value = desired; pre_n++; endfunction
  function void post_randomize(); desired = value; post_n++; endfunction
endclass

class Leaf;
  rand bit [7:0] x;
endclass

class Reg;
  rand Field a, b;
  rand Leaf free;
  function new(); a = new(16); b = new(4); free = new; endfunction
endclass

class Block;
  rand Reg r1, r2;
  rand bit [3:0] k;
  constraint link { r2.b.value == k; }
  function new(); r1 = new; r2 = new; endfunction
endclass

module top;
  Block blk = new;
  int bad = 0, i, frees = 0;
  initial begin
    for (i = 0; i < 20; i++) begin
      // (narrow constraints on three levels: one solution in 2**16 for r1.a)
      if (!blk.randomize() with { blk.r1.a.value inside {16'h1234, 16'hbeef};
                                  blk.r1.b.value == 4'd9 - blk.k;
                                  blk.k > 3; blk.r2.a.value == blk.r1.a.value + 1; }) bad++;
      if (!(blk.r1.a.value inside {16'h1234, 16'hbeef})) bad++;
      if (blk.r1.b.value != 9 - blk.k || blk.k <= 3 || blk.r2.b.value != blk.k) bad++;
      if (blk.r2.a.value != blk.r1.a.value + 1) bad++;
      if (blk.r1.b.value >= 16) bad++;
      if (blk.r1.a.desired != blk.r1.a.value || blk.r2.b.desired != blk.r2.b.value) bad++;
      if (blk.r1.free.x != 0) frees++;
    end
    if (blk.r1.a.pre_n != 20 || blk.r1.a.post_n != 20 || blk.r2.b.post_n != 20) bad++;
    if (frees < 10) bad++;
    // no solution: fails, nothing changes
    i = blk.r1.a.value;
    if (blk.randomize() with { blk.r1.b.value > 20; }) bad++;
    if (blk.r1.a.value != i || blk.r1.a.post_n != 20) bad++;
    // a handle's rand_mode(0): its object keeps its values, its constraints are off
    blk.r1.rand_mode(0);
    blk.r1.b.value = 100;
    blk.r1.b.desired = 100;
    if (!blk.randomize() with { blk.k == 5; }) bad++;
    if (blk.r1.b.value != 100 || blk.r1.a.post_n != 20 || blk.r2.b.value != 5) bad++;
    blk.r1.rand_mode(1);
    // a member's constraint off
    blk.r1.b.constraint_mode(0);
    if (!blk.randomize() with { blk.r1.b.value == 1000; }) bad++;
    if (blk.r1.b.value != 1000) bad++;
    blk.r1.b.constraint_mode(1);
    // an unnamed null handle: not randomized
    blk.r2.a = null;
    if (!blk.randomize() with { blk.r1.a.value == 7; blk.k == 2; }) bad++;
    if (blk.r1.a.value != 7 || blk.r2.b.value != 2) bad++;
    // a named null handle: the objects are randomized on their own first
    if (!blk.randomize() with { blk.r2.a != null -> blk.r2.a.value == 5; }) bad++;
    if (blk.r2.b.value != blk.k) bad++;
    if (bad == 0) $display("PASSED");
    else $display("FAILED %0d", bad);
  end
endmodule
