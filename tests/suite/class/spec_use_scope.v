// A specialization `C #(args)` written as a type takes its arguments where it is written
// (IEEE 1800-2017 8.25): a typedef or parameter of a block, a function or a class; equal
// values give the same class.
class Box #(type T = int, int N = 1);
  T v;
  static int made = 0;
  function new();
    made++;
  endfunction
  function int size();
    return $bits(T) * N;
  endfunction
endclass

class Holder #(int K = 2);
  typedef bit [K*4-1:0] word;
  Box #(word, K) b = new;
endclass

module t;
  localparam int N = 3;
  integer errors = 0;
  task check(input integer line, input [63:0] got, input [63:0] want);
    if (got !== want) begin
      $display("FAILED line %0d: got %0d want %0d", line, got, want);
      errors = errors + 1;
    end
  endtask

  function automatic int in_function();
    typedef logic [4:0] five;
    Box #(five, N) b = new;
    return b.size();
  endfunction

  initial begin
    Holder #(3) h = new;
    check(`__LINE__, in_function(), 15);
    check(`__LINE__, h.b.size(), 36);
    begin
      typedef byte b8;
      Box #(b8, 2) x = new;
      Box #(byte, 2) y = new;
      check(`__LINE__, x.size(), 16);
      // (the same class: one counter)
      check(`__LINE__, Box #(byte, 2)::made, 2);
      y = x;
    end
    if (errors == 0) $display("PASSED");
  end
endmodule
