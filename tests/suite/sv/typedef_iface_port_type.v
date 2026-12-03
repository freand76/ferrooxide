// A typedef of a type of the interface an interface port connects (`typedef port.T name;`,
// IEEE 1800-2017 6.18), in a module's declarations and a function's.
interface types_if #(parameter int W = 8);
  typedef logic [W-1:0] word_t;
  typedef struct packed { logic [3:0] hi; logic [3:0] lo; } pair_t;
endinterface

module user (types_if types);
  typedef types.word_t word_t;
  typedef types.pair_t pair_t;
  word_t w;
  pair_t p;
  function automatic word_t twice(word_t x);
    return x * 2;
  endfunction
  initial begin
    w = '1;
    p = 8'h5a;
    #1;
    if ($bits(w) != 12 || twice(12'd5) != 10 || p.hi != 4'h5 || $bits(pair_t) != 8)
      $display("FAILED %0d %0d %h", $bits(w), twice(12'd5), p.hi);
    else
      $display("PASSED");
  end
endmodule

module test;
  types_if #(12) t();
  user u (t);
endmodule
