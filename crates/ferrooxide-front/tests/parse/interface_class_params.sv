// A class implements a specialization of a parameterized interface class (IEEE 1800-2017
// 8.26): the parameter values are taken in the class's scope.
interface class Source #(type T = int);
  pure virtual function T get();
endclass

class Counter #(int W = 8) implements Source #(logic [W-1:0]);
  logic [W-1:0] n = '1;
  virtual function logic [W-1:0] get();
    n++;
    return n;
  endfunction
endclass

module t;
  initial begin
    Counter #(4) c = new;
    Source #(logic [3:0]) s = c;
    logic [3:0] a, b;
    a = s.get();
    b = s.get();
    if (a == 0 && b == 1 && $bits(s.get()) == 4) $display("PASSED");
    else $display("FAILED: %0d %0d", a, b);
  end
endmodule
