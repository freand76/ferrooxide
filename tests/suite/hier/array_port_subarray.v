// Unpacked array ports connected to subarrays or to arrays of another index range (IEEE
// 1800-2017 23.3.3.5, 7.6): the elements pair up from left to right.
module child (input logic [3:0] i [2], output logic [3:0] o [2]);
  assign o[0] = i[0] + 1;
  assign o[1] = i[1] + 2;
endmodule
module t;
  logic [3:0] x [3][2], y [3][2];
  logic [3:0] p [1:2], q [3:2];
  for (genvar g = 0; g < 3; g++) begin : row
    child c (.i(x[g]), .o(y[g]));
  end
  child d (.i(p), .o(q));
  int ok = 1;
  initial begin
    foreach (x[a, b]) x[a][b] = 4'(a * 2 + b);
    p[1] = 7; p[2] = 9;
    #1 foreach (y[a, b]) if (y[a][b] !== 4'(a * 2 + b + b + 1)) ok = 0;
    // p[1] pairs with i[0], q[3] with o[0]
    if (q[3] !== 8 || q[2] !== 11) ok = 0;
    x[2][1] = 0;
    #1 if (y[2][1] !== 2) ok = 0;
    if (ok) $display("PASSED"); else $display("FAILED %0d %0d", q[3], q[2]);
  end
endmodule
