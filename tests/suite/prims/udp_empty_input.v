// An empty input terminal of a primitive reads as x. An extension with a warning: the
// standard requires an expression there (IEEE 1800-2017 A.5.4).
primitive pick (o, s, a, f);
  output o;
  input s, a, f;
  table
    0 0 ? : 0;
    0 1 ? : 1;
    1 ? 0 : 0;
    1 ? 1 : 1;
  endtable
endprimitive
module t;
  reg s = 0, a = 1;
  wire o, p;
  pick u1 (o, s, a, );
  pick u2 (p, s, , a);
  integer bad = 0;
  initial begin
    #1 if (o !== 1'b1 || p !== 1'bx) bad = bad + 1;
    a = 0;
    #1 if (o !== 1'b0 || p !== 1'bx) bad = bad + 1;
    s = 1;
    #1 if (o !== 1'bx || p !== 1'b0) bad = bad + 1;
    if (bad == 0) $display("PASSED"); else $display("FAILED %0d", bad);
  end
endmodule
