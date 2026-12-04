module m;
  wire r = $rose(a, @(posedge clk));
  wire [3:0] p = $past(v, 2, en, @(negedge clk or posedge rst));
endmodule
