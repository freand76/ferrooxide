// exit: 1
// The base type of an enum given by a type name is checked too: not a struct (IEEE
// 1800-2017 6.19).
module test;
  typedef struct packed { int a; } s_t;
  typedef enum s_t { A } e_t;
  e_t e;
endmodule
