// DPI imports: properties, C names, prototypes whose arguments have no names
typedef struct packed { logic [3:0] a; } s_t;
module m;
  import "DPI-C" context c_f = function int f(input int a, int);
  import "DPI-C" pure function void g(int, bit [7:0], s_t);
  import "DPI-C" task t(input string s, output int y);
endmodule
