// A struct whose members are all of 2-state types is a 2-state type (IEEE 1800-2017 6.11,
// 7.2.1): its variables (module, block, subroutine, class property) start as 0 and keep no
// x or z bits.
module t;
  typedef struct { int a; bit [3:0] b; byte c; } S;
  typedef struct packed { bit [3:0] x; shortint y; } P;
  class C;
    S s;
    P p;
  endclass
  S s;
  P p;
  int errors = 0;

  function automatic void fcheck();
    S fs;
    if (fs.a !== 0 || fs.b !== 0 || fs.c !== 0) begin
      $display("FAILED: function variable starts as %0d %b %0d", fs.a, fs.b, fs.c);
      errors++;
    end
  endfunction

  initial begin
    C c = new;
    begin : blk
      S bs;
      if (bs.a !== 0 || bs.b !== 0 || bs.c !== 0) begin
        $display("FAILED: block variable starts as %0d %b %0d", bs.a, bs.b, bs.c);
        errors++;
      end
    end
    fcheck();
    if (s.a !== 0 || s.b !== 0 || s.c !== 0) begin
      $display("FAILED: module variable starts as %0d %b %0d", s.a, s.b, s.c);
      errors++;
    end
    if (p !== 0) begin
      $display("FAILED: packed variable starts as %b", p);
      errors++;
    end
    if (c.s.a !== 0 || c.s.b !== 0 || c.p !== 0) begin
      $display("FAILED: properties start as %0d %b %b", c.s.a, c.s.b, c.p);
      errors++;
    end
    p = 20'bx0z1_0000_0000_0000_xxxx;
    if (p !== 20'b0001_0000_0000_0000_0000) begin
      $display("FAILED: packed variable keeps x/z bits: %b", p);
      errors++;
    end
    s.b = 4'bz1x0;
    if (s.b !== 4'b0100) begin
      $display("FAILED: member keeps x/z bits: %b", s.b);
      errors++;
    end
    if (errors == 0) $display("PASSED");
  end
endmodule
