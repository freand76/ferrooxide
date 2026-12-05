// $fatal ends the simulation with exit status 1.
module t;
  initial begin #5 $fatal(1, "stop"); end
endmodule
