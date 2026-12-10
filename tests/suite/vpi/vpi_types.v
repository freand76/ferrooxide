// expected
// args: vpi_types.c
// The VPI types of SystemVerilog variables (IEEE 1800-2017 37.17): int, byte,
// shortint, longint, bit, time, logic, a net, an enum, a packed struct and union;
// iterating the int variables of a scope.
module top;
  typedef enum logic [1:0] {A, B, C} e_t;
  typedef struct packed { logic [3:0] hi; logic [3:0] lo; } s_t;
  typedef union packed { logic [7:0] a; logic [7:0] b; } u_t;
  int i; byte b; shortint s; longint l; bit [3:0] bt; time t; logic [2:0] g; wire w;
  e_t e = C; s_t st = 8'h5a; u_t un; enum {X, Y} ie;
  import "DPI-C" context function void types();
  initial types();
endmodule
