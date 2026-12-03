// rand and randc members of rand unpacked struct properties (IEEE 1800-2017 18.4)
module t;
  typedef struct { rand bit [2:0] lo; bit [5:0] keep; rand bit [1:0] hi; } in_t;
  typedef struct {
    rand bit [3:0] a;
    bit [7:0] c;
    rand int signed v;
    randc bit [1:0] r;
    rand in_t in;
    in_t fixed;
  } s_t;
  class C;
    rand s_t s;
    s_t plain;
    rand bit [7:0] x;
    constraint k { s.a < 4; x == s.a + 1; s.v inside {[-3:-1]}; s.in.lo > s.in.hi; }
  endclass
  initial begin
    C o = new;
    int ok = 1;
    bit [3:0] seen = 0;
    bit [3:0] cyc = 0;
    o.s.c = 5;
    o.s.in.keep = 9;
    o.s.fixed.lo = 7;
    o.plain.a = 15;
    repeat (40) begin
      if (!o.randomize()) ok = 0;
      if (!(o.s.a < 4 && o.x == o.s.a + 1 && o.s.v >= -3 && o.s.v <= -1 && o.s.in.lo > o.s.in.hi)) ok = 0;
      if (o.s.c != 5 || o.s.in.keep != 9 || o.s.fixed.lo != 7 || o.s.fixed.hi != 0 || o.plain.a != 15) ok = 0;
      seen[o.s.a] = 1;
    end
    if (seen != 4'b1111) ok = 0;
    // randc: each value once per cycle
    repeat (4) begin
      void'(o.randomize());
      cyc[o.s.r] = 1;
    end
    if (cyc != 4'b1111) ok = 0;
    // with: the constraints name members through the object
    if (!o.randomize() with { s.a == 2; o.s.in.hi == 1; }) ok = 0;
    if (o.s.a != 2 || o.x != 3 || o.s.in.hi != 1) ok = 0;
    // rand_mode(0) of the struct: its members keep their values
    o.s.rand_mode(0);
    if (!o.randomize() with { x == 3; }) ok = 0;
    if (o.s.a != 2 || o.s.in.hi != 1) ok = 0;
    if (o.randomize() with { x == 1; }) ok = 0;
    if (ok) $display("PASSED"); else $display("FAILED %p %0d", o.s, o.x);
  end
endmodule
