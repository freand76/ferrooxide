// Elements of net arrays with several drivers resolve as any net (IEEE 1800-2017 6.5, 6.6.1):
// drivers by name, through ports, of parts, in concatenations, of several dimensions, wired
// nets, strengths, tran and pullup on an element; an array assigned whole seen through a port.
module inv (input [3:0] i, output [3:0] o);
  assign o = ~i;
endmodule
module bufz (inout [3:0] p, input en, input [3:0] d);
  assign p = en ? d : 4'bz;
endmodule
module t;
  logic [3:0] x = 4'hz, y = 4'h9;
  wire [3:0] a [2], b [3:1], m [2][2], s [2], z [2], l [2], u [2];
  wire [1:0][1:0] k [2];
  wand [3:0] w [2];
  logic [3:0] src [2];
  wire [3:0] o, far;
  logic en = 0;
  integer bad = 0;

  assign a[0] = x; assign a[0] = y;
  assign a[1] = y; assign a[1] = x;
  inv i1 (.i(x), .o(b[2]));
  assign b[2] = y;
  assign {b[3], b[1]} = {y, x};
  assign b[1][1:0] = 2'b01;
  assign m[1][0] = x; assign m[1][0] = y; assign m[0][1] = y;
  assign k[1][0] = x[1:0]; assign k[1][1] = y[3:2]; assign k[1] = 4'bz;
  assign w[1] = x; assign w[1] = y;
  assign (strong0, strong1) s[0] = y;
  assign (weak0, weak1) s[0] = 4'h6;
  assign z = src;
  inv i2 (.i(z[1]), .o(o));
  bufz p1 (.p(l[1]), .en(en), .d(4'h5));
  bufz p2 (.p(l[1]), .en(1'b1), .d(x));
  tran t1 [3:0] (l[1], far);
  pullup (u[1][0]);
  assign u[1] = x;

  task check(input integer id, input [11:0] got, input [11:0] want);
    if (got !== want) begin
      bad = bad + 1;
      $display("FAILED %0d: %b, expected %b", id, got, want);
    end
  endtask

  initial begin
    src[0] = 4'h1; src[1] = 4'h4;
    #1;
    check(1, {a[0], a[1]}, 8'h99);
    check(2, {b[3], b[1]}, 8'b1001_zz01);
    check(3, {m[0][0], m[0][1], m[1][0]}, 12'hz99);
    check(4, k[1], 4'b10zz);
    check(5, w[1], 4'h9);
    check(6, s[0], 4'h9);
    check(7, o, 4'hb);
    check(8, {l[1], far}, 8'hzz);
    check(9, u[1], 4'bzzz1);
    x = 4'h6; src[1] = 4'h5; en = 1;
    #1;
    check(11, {a[0], a[1]}, 8'hxx);
    check(12, b[2], 4'h9);
    check(13, b[1], 4'b01xx);
    check(14, m[1][0], 4'hx);
    check(15, k[1], 4'b1010);
    check(16, w[1], 4'h0);
    check(17, o, 4'ha);
    check(18, {l[1], far}, 8'b01xx01xx);
    check(19, u[1], 4'h6);
    y = 4'hz;
    #1;
    check(21, {a[0], a[1], m[1][0]}, 12'h666);
    check(22, s[0], 4'h6);
    if (bad == 0) $display("PASSED");
  end
endmodule
