// flags: -Werror
// An empty input terminal of a primitive gives a warning (an extension); with -Werror the
// design does not run.
primitive buf2 (o, a, f);
  output o;
  input a, f;
  table
    0 ? : 0;
    1 ? : 1;
  endtable
endprimitive
module t;
  reg a = 1;
  wire o;
  buf2 u1 (o, a, );
  initial #1 $display("ran: %b", o);
endmodule
