// exit: 1
// A ref argument that is an associative array element whose array the subroutine also uses
// by name: passed by copy here, which differs from a reference, so it is rejected.
module t;
  int g[int];
  function automatic void f(ref int x); x = 1; g[0] = 2; endfunction
  initial f(g[0]);
endmodule
