// Classes declared in a class (IEEE 1800-2017 8.23): they see the outer class's types and
// static properties; `Outer::Inner` names one outside.
class Outer;
  static int count = 0;
  typedef int word;
  class Inner;
    word v;
    function new(word x);
      v = x;
      count++;
    endfunction
    class Deep;
      task t;
        count += 10;
      endtask
    endclass
  endclass
  Inner in1;
  function new();
    in1 = new(5);
  endfunction
  function int get();
    Inner::Deep d = new;
    d.t();
    return in1.v;
  endfunction
endclass

module t;
  integer errors = 0;
  task check(input integer line, input [63:0] got, input [63:0] want);
    if (got !== want) begin
      $display("FAILED line %0d: got %0d want %0d", line, got, want);
      errors = errors + 1;
    end
  endtask

  initial begin
    Outer o = new;
    Outer::Inner i = new(3);
    check(`__LINE__, Outer::count, 2);
    check(`__LINE__, o.get(), 5);
    check(`__LINE__, i.v, 3);
    check(`__LINE__, Outer::count, 12);
    if (errors == 0) $display("PASSED");
  end
endmodule
