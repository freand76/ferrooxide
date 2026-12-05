// exit: 1
// A ref argument that is an array element whose array the subroutine also uses by name:
// passed by copy here, which differs from a reference, so it is rejected.
module t;
  int g[2];
  function automatic void f(ref int x); x = 1; g[0] = 2; endfunction
  initial f(g[0]);
endmodule
