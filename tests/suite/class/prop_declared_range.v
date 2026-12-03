// Selects of vector class properties declared with a range that is not `[w-1:0]`
// (descending from another bit, ascending, several packed dimensions): reads and writes
// of bits and parts use the declared indices (IEEE 1800-2017 7.4.6, 8.4).
class C;
  logic [7:4] n;
  bit [0:3] u;
  logic [1:0][3:0] m;
  function void set_low();
    n[4] = 1;
  endfunction
endclass

module test;
  integer errors = 0;
  initial begin
    C o = new;
    o.n = 4'b1010;
    o.u = 4'b1100;
    o.m = 8'h5a;
    if (o.n[5] !== 1 || o.n[7:6] !== 2'b10 || o.u[0] !== 1 || o.u[2:3] !== 2'b00) errors++;
    if (o.m[1] !== 4'h5 || o.m[0][2] !== 0 || o.n[4 +: 2] !== 2'b10) errors++;
    o.n[6] = 0;
    o.n[5:4] = 2'b01;
    o.u[3] = 1;
    o.m[0] = 4'h3;
    if (o.n !== 4'b1001 || o.u !== 4'b1101 || o.m !== 8'h53) errors++;
    o.n = 0;
    o.set_low();
    if (o.n !== 4'b0001 || $bits(o.n) != 4) errors++;
    if (errors == 0) $display("PASSED");
    else $display("FAILED %0d", errors);
  end
endmodule
