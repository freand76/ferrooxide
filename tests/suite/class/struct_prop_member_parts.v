// Bit and part selects of members of a struct property, with the members' declared ranges
// (IEEE 1800-2017 7.2.1, 11.5.1): a write changes only the selected bits.
module t;
  typedef struct { logic [8:1] i; logic [0:3] j; logic [7:0] k; } s_t;
  class C;
    s_t s;
  endclass
  initial begin
    C c = new;
    c.s.i = 0; c.s.j = 0; c.s.k = 0;
    c.s.i[4:1] = 'x;
    c.s.i[8] = 1;
    c.s.j[0:1] = 2'b11;
    c.s.k[3:0] = 'x;
    c.s.k[7:6] = 2'b10;
    if (c.s.i === 8'b1000_xxxx && c.s.j === 4'b1100 && c.s.k === 8'b1000_xxxx && c.s.i[8] === 1 && c.s.i[2:1] === 2'bxx && c.s.j[1] === 1)
      $display("PASSED");
    else $display("FAILED %b %b %b", c.s.i, c.s.j, c.s.k);
  end
endmodule
