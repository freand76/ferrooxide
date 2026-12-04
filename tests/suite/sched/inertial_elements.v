// Continuous assignments with a delay to parts of different elements of one array are
// separate targets (IEEE 1800-2017 10.3.3): an update of one does not cancel the other's.
module t;
  reg [3:0] a, b;
  wire [7:0] w [0:3];
  assign #2 w[1][3:0] = a;
  assign #2 w[2][3:0] = b;
  assign #2 w[3] = {a, b};
  assign #2 w[0] = {b, a};
  initial begin
    a = 0; b = 0;
    #5 a = 5; b = 6;
    #5;
    if (w[1][3:0] === 5 && w[2][3:0] === 6 && w[3] === 8'h56 && w[0] === 8'h65) $display("PASSED");
    else $display("FAILED: %h %h %h %h", w[1][3:0], w[2][3:0], w[3], w[0]);
  end
endmodule
