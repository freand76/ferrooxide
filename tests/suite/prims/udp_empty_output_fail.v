// exit: 1
// The output terminal of a primitive is a net (IEEE 1800-2017 A.5.4): it cannot be empty.
primitive buf1 (o, i);
  output o;
  input i;
  table
    0 : 0;
    1 : 1;
  endtable
endprimitive
module t;
  reg i = 0;
  buf1 u1 (, i);
endmodule
