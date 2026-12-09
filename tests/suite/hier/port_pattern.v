// An assignment pattern connected to an input port takes the port's type (IEEE 1800-2017
// 10.9, 23.3.2): a packed array of packed structs, a struct, with defaults and members.
package p;
  typedef struct packed { logic [3:0] a; logic b; } cfg_t;
  parameter cfg_t DEF = '{a: 4'd5, b: 1'b1};
endpackage
module sub(input p::cfg_t [1:0] c, input p::cfg_t d, output logic [9:0] o, output logic [4:0] o2);
  assign o = c;
  assign o2 = d;
endmodule
module t;
  wire [9:0] o, x;
  wire [4:0] o2, x2;
  sub s(.c('{default: p::DEF}), .d('{a: 3, default: 0}), .o(o), .o2(o2));
  sub s2(.c('{p::DEF, '{a: 1, b: 0}}), .d('{default: '1}), .o(x), .o2(x2));
  initial #1 if (o == 10'b01011_01011 && o2 == 5'b00110 && x == 10'b01011_00010 && x2 == 5'b11111) $display("PASSED");
    else $display("FAILED %b %b %b %b", o, o2, x, x2);
endmodule
