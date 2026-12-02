// casts to a type (IEEE 1800-2017 6.24.1), $bits of a type (20.6.2), typed assignment
// patterns and type keys (10.9), $typename (20.6.1): types named through packages, classes
// and type parameters, resolved where the expression is
package p;
  typedef string s_t;
  typedef real r_t;
  typedef logic [11:0] w_t;
  typedef struct packed { logic [3:0] a; logic [7:0] b; } st_t;
  typedef byte arr_t [3];
endpackage

class C;
  typedef logic [5:0] six_t;
  function int f(int x);
    return six_t'(x);
  endfunction
  function int bits();
    return $bits(six_t);
  endfunction
endclass

module m #(parameter type T = logic [2:0]) (output int w, output logic [7:0] v);
  assign w = $bits(T);
  assign v = T'(8'hff);
endmodule

module t;
  integer errors = 0;
  typedef logic [11:0] w12_t;
  string s;
  real r;
  logic [15:0] v;
  p::st_t st;
  int w5;
  logic [7:0] v5;
  C c;
  m #(.T(logic [4:0])) u(w5, v5);

  task check(int line, longint got, longint want);
    if (got !== want) begin
      $display("FAILED line %0d: %0d, want %0d", line, got, want);
      errors++;
    end
  endtask

  initial begin
    s = p::s_t'(16'h4869);       // to a string type of a package: "Hi"
    if (s != "Hi") begin $display("FAILED line %0d: %s", `__LINE__, s); errors++; end
    r = p::r_t'(3);              // to a real type
    if (r != 3.0) begin $display("FAILED line %0d: %f", `__LINE__, r); errors++; end
    v = p::w_t'(16'hffff);
    check(`__LINE__, v, 16'h0fff);
    check(`__LINE__, $bits(p::w_t), 12);
    check(`__LINE__, $bits(p::st_t), 12);
    check(`__LINE__, $bits(p::arr_t), 24);
    st = p::st_t'{4'h3, 8'h5a};
    check(`__LINE__, st, 12'h35a);
    st = p::st_t'('{b: 8'h11, a: 4'h2});
    check(`__LINE__, st, 12'h211);
    st = '{logic [3:0]: 4'h1, default: 8'h0};
    check(`__LINE__, st, 12'h100);
    v = {<< w12_t {16'h0123}};
    check(`__LINE__, v, 16'h1230);
    c = new;
    check(`__LINE__, c.f(127), 63);
    check(`__LINE__, c.bits(), 6);
    #1;
    check(`__LINE__, w5, 5);
    check(`__LINE__, v5, 8'h1f);
    if ($typename(p::w_t) != "logic[11:0]") begin $display("FAILED line %0d: %s", `__LINE__, $typename(p::w_t)); errors++; end
    if ($typename(p::arr_t) != "byte$[0:2]") begin $display("FAILED line %0d: %s", `__LINE__, $typename(p::arr_t)); errors++; end
    if (errors == 0) $display("PASSED");
  end
endmodule
