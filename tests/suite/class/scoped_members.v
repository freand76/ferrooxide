// `C::x` of a class's members (IEEE 1800-2017 8.23): static properties used as variables
// (methods of a queue, foreach, selects, assignments), static methods with and without
// parentheses, parameters and enum constants, through a typedef of the class. Inside a
// parameterized class its name without parameter values is the own specialization (8.25.1).
module t;
  integer fails = 0;
  task check(input integer line, input integer got, input integer want);
    if (got !== want) begin
      $display("FAILED line %0d: got %0d want %0d", line, got, want);
      fails++;
    end
  endtask

  class C;
    typedef enum {A, B, D} e_t;
    parameter int P = 7;
    static int q[$];
    static int a[3];
    static e_t st;
    static function int n();
      return q.size();
    endfunction
  endclass
  typedef C C_t;

  class Par #(int N = 1);
    static int q[$];
    static int cnt;
    static function void add();
      Par::q.push_back(N);
      Par::cnt += N;
    endfunction
    function int total();
      int s = 0;
      foreach (Par::q[i]) s += Par::q[i];
      return s * 100 + Par::q.size();
    endfunction
  endclass

  initial begin
    Par #(2) p2;
    Par #(5) p5;
    C::q.push_back(4);
    C::q.push_back(6);
    check(`__LINE__, C::q.size(), 2);
    check(`__LINE__, C::n(), 2);
    check(`__LINE__, C::n, 2);
    check(`__LINE__, C_t::q[1], 6);
    C::a[1] = 9;
    C_t::a[2] = 3;
    foreach (C::a[i]) check(`__LINE__, C::a[i], i == 0 ? 0 : i == 1 ? 9 : 3);
    check(`__LINE__, C::a[1][3:0], 9);
    check(`__LINE__, C::P, 7);
    C::st = C::B;
    check(`__LINE__, C::st, 1);
    check(`__LINE__, C_t::D, 2);
    Par#(2)::add();
    Par#(2)::add();
    Par#(5)::add();
    p2 = new;
    p5 = new;
    check(`__LINE__, p2.total(), 402);
    check(`__LINE__, p5.total(), 501);
    check(`__LINE__, Par#(2)::cnt, 4);
    check(`__LINE__, Par#(5)::cnt, 5);
    if (fails == 0) $display("PASSED");
  end
endmodule
