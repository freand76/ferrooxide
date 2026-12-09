// args: dpi_export_call.c
// Exported functions and a task without timing called from foreign code (IEEE 1800-2017 35.7): arguments and
// results of the H.7.4 types, outputs, a recursion through an import, and the instance
// a context import's scope or svSetScope chooses.
module counter;
  int n;
  export "DPI-C" function sv_count;
  import "DPI-C" context function int c_count_here();
  function int sv_count();
    n++;
    return n;
  endfunction
endmodule

typedef real real_t;

module top;
  typedef real_t my_real;
  export "DPI-C" function sv_add;
  export "DPI-C" sv_half = function half;
  export "DPI-C" function sv_shalf;
  export "DPI-C" function sv_name;
  export "DPI-C" function sv_outs;
  export "DPI-C" function sv_vec;
  export "DPI-C" function sv_fact;
  export "DPI-C" function sv_logic;
  export "DPI-C" task sv_task;
  export "DPI-C" function sv_treal;
  import "DPI-C" context function int c_run();
  import "DPI-C" context function int c_fact(input int n);
  import "DPI-C" context function int c_count_in(input string inst);

  counter a();
  counter b();
  int ok = 1;
  int calls;

  function int sv_add(input int x, input int y);
    calls++;
    return x + y;
  endfunction
  function real half(input real x);
    return x / 2;
  endfunction
  function shortreal sv_shalf(input shortreal x);
    return x / 2;
  endfunction
  function string sv_name(input int k);
    return k == 1 ? "one" : "other";
  endfunction
  function void sv_outs(input int x, output int y, output logic [3:0] v, output string s);
    y = x + 1;
    v = 4'b01z1;
    s = "out";
  endfunction
  function void sv_vec(input bit [39:0] v, output int lo);
    lo = v[7:0];
  endfunction
  // (automatic: each activation has its own k)
  function automatic int sv_fact(input int k);
    return k * c_fact(k - 1);
  endfunction
  function logic sv_logic(input logic x);
    return ~x;
  endfunction

  function my_real sv_treal(input my_real x);
    return x * 2;
  endfunction
  task sv_task(input int x, output int y);
    y = x * 10;
  endtask

  task check(input bit cond, input string what);
    if (!cond) begin
      $display("FAILED %s", what);
      ok = 0;
    end
  endtask

  initial begin
    check(c_run() == 1, "types");
    check(calls == 1, "a function's side effect");
    check(c_fact(5) == 120, "recursion through an import");
    check(c_count_in("top.a") == 1 && c_count_in("top.a") == 2 && c_count_in("top.b") == 1, "svSetScope");
    check(a.n == 2 && b.n == 1, "instance variables");
    check(b.c_count_here() == 2 && a.n == 2, "the import's scope");
    if (ok) $display("PASSED");
  end
endmodule
