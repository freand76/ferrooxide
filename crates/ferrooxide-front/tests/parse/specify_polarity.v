// Module paths with polarity operators (IEEE 1800-2017 30.4.2), written apart from the
// arrow and joined to it, and sources with selects.
module m(input [1:0] a, input c, output [1:0] y, output z);
  specify
    (c- => z) = 1;
    (c + => z) = (1, 2);
    (a[0] -=> y[0]) = 1;
    (a, c +*> y) = 2;
    (posedge c => (z +: a[1])) = 3;
  endspecify
endmodule
