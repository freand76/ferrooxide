// Multi-dimensional unpacked array ports connected to arrays of the same shape (IEEE
// 1800-2017 23.3.3.5): the port is the connected array, read and written element by element.
module child (input logic [3:0] i [2][3], output logic [3:0] o [2][3]);
  always_comb
    for (int a = 0; a < 2; a++)
      for (int b = 0; b < 3; b++)
        o[a][b] = i[a][b] + 4'(a * 3 + b);
endmodule
module t;
  logic [3:0] x [2][3], y [2][3];
  child c (.i(x), .o(y));
  int ok = 1;
  initial begin
    foreach (x[a, b]) x[a][b] = 4'(a + b);
    #1 foreach (y[a, b]) if (y[a][b] !== 4'(a + b + a * 3 + b)) ok = 0;
    x[1][2] = 0;
    #1 if (y[1][2] !== 5 || y[0][0] !== 0) ok = 0;
    if (ok) $display("PASSED"); else $display("FAILED");
  end
endmodule
