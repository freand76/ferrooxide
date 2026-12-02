// A specialization named in an expression (`C #(args)::x`, `C #(args)::f()`,
// `C #(args)::new`, `C #(args)::T` as a type) takes its arguments where it is written
// (IEEE 1800-2017 8.25): a typedef or parameter of a block, a function or a class.
// Static properties of a specialization are assignment targets, also their
// elements; a typedef of a specialization names its class (`T::x`).
class Box #(type T = int, int N = 1);
  typedef T elem_t;
  typedef Box #(T, N) this_t;
  static int count = 0;
  static int arr[4];
  static function int size();
    return $bits(T) * N;
  endfunction
endclass

class User #(int K = 2);
  typedef bit [K*4-1:0] word;
  static function int via_class();
    Box #(word, K)::count++;
    return Box #(word, K)::size();
  endfunction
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
    Box #(five, N)::count = 7;
    return Box #(five, N)::size();
  endfunction

  initial begin
    check(`__LINE__, in_function(), 15);
    check(`__LINE__, Box #(logic [4:0], 3)::count, 7);
    check(`__LINE__, User #(3)::via_class(), 36);
    check(`__LINE__, Box #(bit [11:0], 3)::count, 1);
    begin
      typedef byte b8;
      typedef Box #(b8, 2) B;
      Box #(b8, 2)::elem_t e = 8'h7f;
      Box #(b8, 2) h = Box #(b8, 2)::new;
      Box #(b8, 2)::arr[1] = 5;
      Box #(b8, 2)::arr[2] += 3;
      check(`__LINE__, $bits(e), 8);
      check(`__LINE__, Box #(byte, 2)::size(), 16);
      check(`__LINE__, Box #(b8, 2)::this_t::size(), 16);
      check(`__LINE__, B::arr[1] + B::arr[2], 8);
      check(`__LINE__, h != null, 1);
    end
    if (errors == 0) $display("PASSED");
  end
endmodule
