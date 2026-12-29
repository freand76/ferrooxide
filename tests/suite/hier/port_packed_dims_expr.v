// A port with several packed dimensions keeps them when it is connected to an expression
// (a constant, a concatenation, a part-select), not only to a whole signal
// (IEEE 1800-2017 7.4.1, 23.3.3).
module child (input logic [1:0][1:0] u, output logic [1:0][1:0] y, output logic [3:0] p);
  assign p = {u[1][1], u[1][0], u[0][1], u[0][0]};
  assign y[0] = u[1];
  assign y[1] = u[0];
endmodule

module t;
  logic [3:0] sig = 4'b0110;
  logic [1:0] hi = 2'b01, lo = 2'b00;
  logic [7:0] wide = 8'b0010_1101;
  wire [3:0] ps, pk, pc, pp, ys, yk, yc;
  wire [7:0] yp;
  integer bad = 0;

  child c_sig    (.u(sig),       .y(ys),      .p(ps));
  child c_const  (.u(4'b0100),   .y(yk),      .p(pk));
  child c_concat (.u({hi, lo}),  .y(yc),      .p(pc));
  child c_part   (.u(wide[5:2]), .y(yp[5:2]), .p(pp));

  task check(input [8*8-1:0] what, input [3:0] got, input [3:0] want);
    if (got !== want) begin
      bad = bad + 1;
      $display("FAILED %0s: %b, expected %b", what, got, want);
    end
  endtask

  initial begin
    #1;
    check("sig p", ps, 4'b0110);
    check("sig y", ys, 4'b1001);
    check("const p", pk, 4'b0100);
    check("const y", yk, 4'b0001);
    check("concat p", pc, 4'b0100);
    check("concat y", yc, 4'b0001);
    check("part p", pp, 4'b1011);
    check("part y", yp[5:2], 4'b1110);
    hi = 2'b10; lo = 2'b01; wide = 8'b0001_1000;
    #1;
    check("concat p", pc, 4'b1001);
    check("concat y", yc, 4'b0110);
    check("part p", pp, 4'b0110);
    check("part y", yp[5:2], 4'b1001);
    if (bad == 0) $display("PASSED");
  end
endmodule
