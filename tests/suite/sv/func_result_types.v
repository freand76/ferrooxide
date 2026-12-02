// Function results of the types a declaration can have (IEEE 1800-2017 13.4): a struct, an
// enum, several packed dimensions, a queue and a queue of queues, an unpacked array, a
// type parameter's type, and a method override whose result type is written another way
// but matches (8.20, 6.22.1).
typedef struct packed { logic [3:0] a; byte b; } s_t;
typedef enum logic [1:0] { R, G, B } c_t;
typedef int q_t[$];
typedef int qq_t[$][$];
typedef byte a_t [3];
typedef logic [7:0] u8;

class base #(type T = int);
  virtual function T get(); return T'(5); endfunction
  virtual function u8 val(); return 1; endfunction
endclass

class derived extends base #(shortint);
  virtual function shortint get(); return -2; endfunction
  virtual function logic [7:0] val(); return 9; endfunction
endclass

module t;
  integer errors = 0;
  function s_t mk(input logic [3:0] a, input byte b); return '{a, b}; endfunction
  function c_t next(input c_t c); return c_t'(c + 1); endfunction
  function logic [1:0][3:0] two(); return 8'h5a; endfunction
  function q_t q3(); return '{1, 2, 3}; endfunction
  function qq_t qq(); qq_t r; r.push_back('{4}); r.push_back('{5, 6}); return r; endfunction
  function a_t arr(); return '{7, 8, 9}; endfunction

  initial begin
    base #(byte) b8 = new;
    base #(shortint) bd;
    derived d = new;
    a_t x;
    q_t q;
    qq_t z;
    bd = d;
    if (mk(4'h3, 8'h44) !== 12'h344) begin $display("FAILED: struct result"); errors++; end
    if (next(R) != G || next(G).name() != "B") begin $display("FAILED: enum result"); errors++; end
    if (two() !== 8'h5a || $bits(two()) != 8) begin $display("FAILED: packed dims result"); errors++; end
    q = q3();
    if (q.size() != 3 || q[2] != 3) begin $display("FAILED: queue result"); errors++; end
    z = qq();
    if (z.size() != 2 || z[1].size() != 2 || z[1][1] != 6) begin $display("FAILED: queue of queues result"); errors++; end
    x = arr();
    if (x[0] != 7 || x[2] != 9) begin $display("FAILED: array result"); errors++; end
    if (b8.get() !== 8'sd5 || $bits(b8.get()) != 8) begin $display("FAILED: type parameter result"); errors++; end
    if (bd.get() != -2 || bd.val() != 9) begin $display("FAILED: override"); errors++; end
    if (errors == 0) $display("PASSED");
  end
endmodule
