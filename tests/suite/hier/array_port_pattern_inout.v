// An assignment pattern of nets connected to an unpacked array inout port joins each item
// with its element in both directions (IEEE 1800-2017 10.9, 23.3.3): whole nets, selects,
// concatenations, elements of net arrays, nested patterns; conflicts resolve to x.
module io (inout wire [3:0] v [1:0], input logic [1:0] en, input logic [3:0] d, output logic [7:0] seen);
  assign v[1] = en[1] ? d : 4'bz;
  assign v[0] = en[0] ? ~d : 4'bz;
  assign seen = {v[1], v[0]};
endmodule
module io2 (inout wire [1:0] v [2][2], input logic en, input logic [7:0] d);
  assign {v[0][0], v[0][1], v[1][0], v[1][1]} = en ? d : 8'bz;
endmodule
module outer (inout wire [3:0] v [1:0], input logic [1:0] en, input logic [3:0] d, output logic [7:0] seen);
  io inner (.v(v), .en(en), .d(d), .seen(seen));
endmodule

module t;
  wire [3:0] a, c;
  wire [7:0] bus;
  wire e;
  wire [2:0] f;
  wire [3:0] arr [0:2];
  wire [1:0] p, q, row [2];
  logic [1:0] en1 = 0, en2 = 0, en3 = 0;
  logic en4 = 0;
  logic [3:0] d1 = 4'h3, d2 = 4'h5, ext = 4'bz;
  logic [7:0] d4 = 8'h1b;
  wire [7:0] s1, s2, s3;
  integer bad = 0;

  io    c1 (.v('{a, bus[5:2]}), .en(en1), .d(d1), .seen(s1));
  outer c2 (.v('{a, {e, f}}), .en(en2), .d(d2), .seen(s2));
  io    c3 (.v('{arr[1], c}), .en(en3), .d(d1), .seen(s3));
  io2   c4 (.v('{'{p, q}, row}), .en(en4), .d(d4));
  assign arr[1] = ext;
  assign row[1] = ext[1:0];

  task check(input integer id, input [15:0] got, input [15:0] want);
    if (got !== want) begin
      bad = bad + 1;
      $display("FAILED %0d: %b, expected %b", id, got, want);
    end
  endtask

  initial begin
    #1;
    check(1, {a, s1, s2[7:4]}, 16'hzzzz);
    en1 = 2'b11;
    #1; // c1 drives; c2 sees it on a
    check(2, {a, bus, e, f}, {4'h3, 8'bzz1100zz, 4'hz});
    check(3, {s1, s2}, 16'h3c3z);
    en1 = 2'b00; en2 = 2'b11;
    #1; // the other way
    check(4, {a, e, f, s1}, {4'h5, 4'ha, 8'h5z});
    en1 = 2'b10;
    #1; // both drive a
    check(5, {a, s1[7:4], s2[7:4]}, {4'b0xx1, 4'b0xx1, 4'b0xx1});
    ext = 4'h9;
    #1; // the parent drives an element, the child reads it
    check(6, {arr[0], arr[1], arr[2], s3[7:4]}, 16'hz9z9);
    en3 = 2'b11;
    #1;
    check(7, {arr[1], s3, c}, {4'bx0x1, 4'bx0x1, 4'hc, 4'hc});
    ext = 4'bz;
    #1;
    check(8, {arr[1], s3, c}, 16'h33cc);
    en4 = 1;
    #1;
    check(9, {p, q, row[0], row[1]}, 8'h1b);
    en4 = 0; ext = 4'b1101;
    #1;
    check(10, {p, q, row[0], row[1], c4.v[1][1]}, 10'bzzzzzz0101);
    if (bad == 0) $display("PASSED");
  end
endmodule
