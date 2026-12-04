// exit: 1
// A bind target must be a module or interface (binding into one instance is not supported).
module m; endmodule
module t;
  bind nosuch m u ();
endmodule
