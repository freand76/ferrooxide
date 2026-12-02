// exit: 1
// The members of a packed struct are integral, also through a type name (IEEE 1800-2017
// 7.2.1).
module test;
  typedef real r_t;
  typedef struct packed { r_t r; } s_t;
  s_t s;
endmodule
