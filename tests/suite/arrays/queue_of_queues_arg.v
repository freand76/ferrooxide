// A subroutine argument that is a queue of a queue typedef (`input Q a[$]`).
module t;
  typedef int Q[$];
  function int f(input Q a[$]);
    return a.size() * 10 + a[1].size() + a[1][0];
  endfunction
  Q qq[$];
  Q x;
  initial begin
    x = {7, 8};
    qq.push_back(x);
    qq.push_back(x);
    if (f(qq) !== 29) $display("FAILED: %0d", f(qq));
    else $display("PASSED");
  end
endmodule
