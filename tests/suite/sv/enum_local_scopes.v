// Enum constants belong to the scope that declares the enum type (IEEE
// 1800-2017 6.19): a block, a subroutine, a class, a function's result, a
// struct member; in order with the parameters around them.
module top;
  localparam W = 3;

  function automatic int f(input int k);
    localparam int BASE = 10;
    typedef enum {FA = BASE, FB} fe_t;
    localparam int AFTER = FB + 1;
    enum {GA = AFTER, GB} g;
    g = GB;
    return k == 0 ? g : FA;
  endfunction

  function enum logic [1:0] {RA, RB = 2} pick(input bit b);
    return b ? RB : RA;
  endfunction

  typedef struct packed { enum logic [W-1:0] {SA = W, SB} m; } s_t;

  class C;
    localparam int P = 4;
    typedef enum {CA = P, CB} ce_t;
    localparam int Q = CB * 2;
    enum {DA = Q, DB} d = DB;
    function int sum();
      return CA + CB + Q + d;
    endfunction
  endclass

  int errors = 0;
  s_t s;
  C c;

  initial begin : blk
    typedef enum {BA = 7, BB} be_t;
    enum {XA, XB, XC} x;
    be_t b;
    x = XC;
    b = BB;
    if (x != 2 || b != 8 || BA != 7 || x.name() != "XC" || b.prev().name() != "BA") begin
      $display("FAILED: block enums %0d %0d", x, b);
      errors++;
    end
    if (f(0) != 13 || f(1) != 10) begin
      $display("FAILED: subroutine enums %0d %0d", f(0), f(1));
      errors++;
    end
    if (pick(1) != RB || pick(0) != RA || RB != 2) begin
      $display("FAILED: result enum");
      errors++;
    end
    s.m = SB;
    if (s.m != 4 || SA != 3 || s.m.name() != "SB") begin
      $display("FAILED: struct member enum %0d", s.m);
      errors++;
    end
    c = new;
    if (c.sum() != 4 + 5 + 10 + 11 || C::CB != 5 || c.d.name() != "DB") begin
      $display("FAILED: class enums %0d", c.sum());
      errors++;
    end
    if (errors == 0) $display("PASSED");
  end
endmodule
