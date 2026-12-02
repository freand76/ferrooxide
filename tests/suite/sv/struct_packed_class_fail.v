// exit: 1
// A class handle is not integral: no member of a packed struct (IEEE 1800-2017 7.2.1).
class C;
endclass
module test;
  typedef struct packed { C c; } s_t;
  s_t s;
endmodule
