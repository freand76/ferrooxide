// Names in methods (IEEE 1800-2017 8.11, 8.25): a property or method of the class or of a
// base class, also one given by a type parameter, hides a name of the enclosing scope;
// a local declaration hides the member.
module t;
  int x = 99;
  int q[$];
  function int get();
    return 1000;
  endfunction
  task bump();
    x = -1;
  endtask

  class B;
    int x = 1;
    int q[$];
    function int get();
      return 10 * x;
    endfunction
    task bump();
      x++;
    endtask
  endclass
  class D #(type T = B) extends T;
    function int f();
      bump();
      q.push_back(x);
      return x + get() + q.size();
    endfunction
    function int g(int x);
      return x;
    endfunction
  endclass

  integer errors = 0;
  task check(input integer line, input [63:0] got, input [63:0] want);
    if (got !== want) begin
      $display("FAILED line %0d: got %0d want %0d", line, got, want);
      errors = errors + 1;
    end
  endtask

  initial begin
    D d = new;
    check(`__LINE__, d.f(), 2 + 20 + 1);
    check(`__LINE__, d.q[0], 2);
    check(`__LINE__, d.g(7), 7);
    check(`__LINE__, x, 99);
    check(`__LINE__, q.size(), 0);
    if (errors == 0) $display("PASSED");
  end
endmodule
