// exit: 1
// An unpacked struct as an associative array key type is not supported (a packed one is
// a vector key).
module test;
  typedef struct { int a; } u_t;
  int x[u_t];
endmodule
