// An assignment pattern of targets connected to an unpacked array output port takes the
// port's elements (IEEE 1800-2017 10.9, 23.3.3): positional left to right in both index
// directions, nets, variables, selects and concatenations, nested patterns, arrays as inner
// elements, element types with several packed dimensions, 2-state, real and string elements.
module down (input logic [7:0] i, output logic [1:0] v [3:0]);
  assign {v[3], v[2], v[1], v[0]} = i;
endmodule
module up (input logic [7:0] i, output logic [3:0] v [1:2]);
  always_comb begin
    v[1] = i[7:4];
    v[2] = i[3:0];
  end
endmodule
module multi (input logic [15:0] i, output logic [3:0] v [2][1:0]);
  assign {v[0][1], v[0][0], v[1][1], v[1][0]} = i;
endmodule
module packd (input logic [3:0] i, output logic [1:0][1:0] v [2]);
  assign v[0][1] = i[3:2];
  assign v[0][0] = i[1:0];
  assign v[1] = ~i;
endmodule
module two (input logic [3:0] i, output bit [3:0] v [2]);
  always_comb begin
    v[0] = i;
    v[1] = 4'b1x0z;
  end
endmodule
module others (input logic i, output real r [2], output string s [2]);
  always_comb begin
    r[0] = i ? 1.5 : 2.5;
    r[1] = 4.0;
    s[0] = i ? "one" : "zero";
    s[1] = "x";
  end
endmodule

module t;
  logic [15:0] i = 16'h1b2c;
  wire [1:0] a, b;
  logic [1:0] c;
  logic [7:0] d = 0;
  wire [7:0] w;
  wire e, f;
  wire [2:0] g;
  logic [3:0] m, n, row [1:0];
  wire [3:0] p, q, x, y;
  real r0, r1;
  string s0, s1;
  integer bad = 0;

  down   c1 (.i(i[15:8]), .v('{a, b, c, w[5:4]}));
  up     c2 (.i(i[7:0]), .v('{{e, g}, w[3:0]}));
  multi  c3 (.i(i), .v('{'{m, n}, row}));
  packd  c4 (.i(i[3:0]), .v('{p, q}));
  two    c5 (.i(i[3:0]), .v('{x, y}));
  others c6 (.i(i[0]), .r('{r0, r1}), .s('{s0, s1}));

  task check(input integer id, input [15:0] got, input [15:0] want);
    if (got !== want) begin
      bad = bad + 1;
      $display("FAILED %0d: %h, expected %h", id, got, want);
    end
  endtask

  initial begin
    #1;
    check(1, {a, b, c, w[5:4]}, 8'h1b);
    check(2, {e, g, w[3:0]}, 8'h2c);
    check(3, {m, n, row[1], row[0]}, 16'h1b2c);
    check(4, {p, q}, 8'hc3);
    check(5, {x, y}, 8'hc8);
    check(6, w[7:6], 2'bzz);
    if (r0 != 2.5 || r1 != 4.0 || s0 != "zero" || s1 != "x") begin bad = bad + 1; $display("FAILED real/string"); end
    i = 16'he4d7;
    #1;
    check(11, {a, b, c, w[5:4]}, 8'he4);
    check(12, {e, g, w[3:0]}, 8'hd7);
    check(13, {m, n, row[1], row[0]}, 16'he4d7);
    check(14, {p, q}, 8'h78);
    check(15, {x, y}, 8'h78);
    if (r0 != 1.5 || s0 != "one") begin bad = bad + 1; $display("FAILED real/string change"); end
    if (bad == 0) $display("PASSED");
  end
endmodule
