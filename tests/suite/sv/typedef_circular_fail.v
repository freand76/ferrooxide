// exit: 1
// a type defined through itself (IEEE 1800-2017 6.18)
module top;
  typedef T1;
  typedef T1 T2;
  typedef T2 T1;
  T2 x;
endmodule
