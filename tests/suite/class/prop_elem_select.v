// Bit and part selects of elements of fixed-size array properties, read and written, with
// the elements' declared ranges (IEEE 1800-2017 7.4.5, 11.5.1).
module t;
  class C;
    logic [7:0] a[3];
    bit [8:1] b[2];
    logic [0:7] u[2];
    logic [3:0] m[2][3];
  endclass
  initial begin
    C c = new;
    int k = 1, ok = 1;
    c.a[1] = 8'h0f;
    if (c.a[1][0] !== 1 || c.a[1][7:4] !== 4'h0 || c.a[k][k] !== 1 || c.a[1][k+:2] !== 2'b11) ok = 0;
    c.a[1][7] = 1;
    c.a[1][6:5] = 2'b1x;
    c.a[k][k] = 0;
    if (c.a[1] !== 8'b11x0_1101 || c.a[0] !== 8'bx || c.a[2] !== 8'bx) ok = 0;
    c.b[1] = 0;
    c.b[1][8] = 1;
    c.b[k][2:1] = 2'b11;
    if (c.b[1] !== 8'b1000_0011 || c.b[1][8] !== 1 || c.b[1][7] !== 0 || c.b[1][2:1] !== 2'b11 || c.b[0] !== 0) ok = 0;
    c.u[0] = 8'b1100_0000;
    c.u[0][7] = 1;
    if (c.u[0] !== 8'b1100_0001 || c.u[0][0] !== 1 || c.u[0][0:3] !== 4'b1100) ok = 0;
    c.m[1][2] = 4'b0000;
    c.m[1][2][3] = 1;
    c.m[k][2][1:0] = 2'b10;
    if (c.m[1][2] !== 4'b1010 || c.m[1][2][3] !== 1 || c.m[1][1] !== 4'bx) ok = 0;
    if (ok) $display("PASSED"); else $display("FAILED %b %b %b %b", c.a[1], c.b[1], c.u[0], c.m[1][2]);
  end
endmodule
