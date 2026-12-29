// An assignment pattern connected to an unpacked array input port gives the port's elements
// (IEEE 1800-2017 10.9.1, 23.3.3): positional left to right in both index directions, keys,
// `default:`, replication, nested patterns, arrays as inner elements, element types with
// several packed dimensions, 2-state, real, string and struct elements.
package p;
  typedef struct packed { logic [3:0] a; logic b; } cfg_t;
endpackage
module down (input logic [1:0] v [3:0], output logic [7:0] o);
  assign o = {v[3], v[2], v[1], v[0]};
endmodule
module up (input logic [3:0] v [1:3], output logic [11:0] o);
  assign o = {v[1], v[2], v[3]};
endmodule
module multi (input logic [3:0] v [2][1:0], output logic [15:0] o);
  assign o = {v[0][1], v[0][0], v[1][1], v[1][0]};
endmodule
module packd (input logic [1:0][1:0] v [2], output logic [3:0] o);
  assign o = {v[0][1], v[1][0]};
endmodule
module two (input bit [3:0] v [2], output logic [7:0] o);
  assign o = {v[0], v[1]};
endmodule
module structs (input p::cfg_t v [2], output logic [4:0] o);
  assign o = {v[0].a, v[1].b};
endmodule
module others (input real r [2], input string s [2]);
endmodule

module t;
  logic [1:0] a = 2'b01, b = 2'b10;
  logic [3:0] n = 4'h3;
  logic [3:0] row [1:0];
  real x = 1.5;
  wire [7:0] o1, o2, o3, o9;
  wire [11:0] o4, o5;
  wire [15:0] o6, o7;
  wire [3:0] o8;
  wire [4:0] o10;
  integer bad = 0;

  down    c1 (.v('{2'b00, a, b, 2'b11}), .o(o1));
  down    c2 (.v('{2: b, default: a}), .o(o2));
  down    c3 (.v('{4{a}}), .o(o3));
  up      c4 (.v('{n, n + 4'd1, 'hf}), .o(o4));
  up      c5 (.v('{default: '1}), .o(o5));
  multi   c6 (.v('{'{4'h1, n}, row}), .o(o6));
  multi   c7 (.v('{1: '{default: n}, default: 4'h7}), .o(o7));
  packd   c8 (.v('{{a, b}, {b, a}}), .o(o8));
  two     c9 (.v('{4'b1x0z, n}), .o(o9));
  structs c10 (.v('{'{a: n, b: 1'b0}, '{a: 4'd0, b: a[0]}}), .o(o10));
  others  c11 (.r('{x, 2.5}), .s('{"ab", "cde"}));

  task check(input integer id, input [15:0] got, input [15:0] want);
    if (got !== want) begin
      bad = bad + 1;
      $display("FAILED %0d: %h, expected %h", id, got, want);
    end
  endtask

  initial begin
    row[1] = 4'ha; row[0] = 4'hb;
    #1;
    check(1, o1, 8'b00_01_10_11);
    check(2, o2, 8'b01_10_01_01);
    check(3, o3, 8'b01_01_01_01);
    check(4, o4, 12'h34f);
    check(5, o5, 12'hfff);
    check(6, o6, 16'h13ab);
    check(7, o7, 16'h7733);
    check(8, o8, 4'b01_01);
    check(9, o9, 8'h83);
    check(10, o10, 5'b0011_1);
    if (c11.r[0] != 1.5 || c11.r[1] != 2.5) begin bad = bad + 1; $display("FAILED real"); end
    if (c11.s[0] != "ab" || c11.s[1] != "cde") begin bad = bad + 1; $display("FAILED string"); end
    a = 2'b10; b = 2'b01; n = 4'h8; row[0] = 4'hc; x = 3.0;
    #1;
    check(11, o1, 8'b00_10_01_11);
    check(12, o2, 8'b10_01_10_10);
    check(13, o3, 8'b10_10_10_10);
    check(14, o4, 12'h89f);
    check(16, o6, 16'h18ac);
    check(17, o7, 16'h7788);
    check(18, o8, 4'b10_10);
    check(19, o9, 8'h88);
    check(20, o10, 5'b1000_0);
    if (c11.r[0] != 3.0) begin bad = bad + 1; $display("FAILED real change"); end
    if (bad == 0) $display("PASSED");
  end
endmodule
