// exit: 1
// A ref argument of a task that can wait, given an associative array element: passed by copy
// here, which differs from a reference while the task waits, so it is rejected.
module t;
  int z[int];
  task automatic waits(ref int x); #1 x = 3; endtask
  initial waits(z[1]);
endmodule
