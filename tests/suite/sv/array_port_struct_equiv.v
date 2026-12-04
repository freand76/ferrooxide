// An unpacked array port of a packed struct type connected to an array of another packed
// struct type of the same width (equivalent types, IEEE 1800-2017 6.22.2): the elements'
// bits pair up.
typedef struct packed { logic [3:0] a; logic [3:0] b; } r_t;
typedef struct packed { logic [3:0] x; logic [3:0] y; } s_t;
module m (input r_t req_i [2], output logic [3:0] a1, b0);
  assign a1 = req_i[1].a;
  assign b0 = req_i[0].b;
endmodule
module top;
  s_t req [2];
  logic [3:0] a1, b0;
  m u(.req_i(req), .a1(a1), .b0(b0));
  initial begin
    req[0] = '{x: 1, y: 2};
    req[1] = '{x: 3, y: 4};
    #1 if (a1 === 3 && b0 === 2) $display("PASSED"); else $display("FAILED %0d %0d", a1, b0);
  end
endmodule
