// `import "DPI-C"` declares a foreign function or task (IEEE 1800-2017
// 35.5) at file scope, in a package, a module and a generate block, with
// `pure`/`context`, a C name and arguments without names (A.2.7). Without
// foreign code the imports elaborate; nothing here calls them.
typedef struct packed { logic [3:0] a; } s_t;
import "DPI-C" function int unit_add(input int a, input int b);

package p;
  import "DPI-C" context function void p_fill(output longint x, inout byte buffer[]);
  function int twice(int v);
    return 2 * v;
  endfunction
endpackage

module top;
  import p::*;
  import "DPI-C" pure function real c_sin(real x);
  import "DPI-C" my_task = task t_task(input string s);
  import "DPI-C" function void nameless(int, input bit [7:0], s_t, output int y);
  import "DPI-C" function chandle h_new();
  if (1) begin : g
    import "DPI-C" function bit g_f(longint unsigned a);
  end
  int y = 0;
  initial begin
    if (0) begin
      y = unit_add(1, 2);
      nameless(1, 8'h2, '0, y);
      t_task("x");
    end
    if (y == 0 && twice(3) == 6) $display("PASSED");
    else $display("FAILED");
  end
endmodule
