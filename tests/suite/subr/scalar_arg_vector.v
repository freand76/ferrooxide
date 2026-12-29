// A task or function argument whose direction declaration has no range takes that of its
// variable declaration. An extension with a warning: the standard requires the same range in
// both (IEEE 1364-2005 10.2.1, 12.3.3); old generated netlists are written so.
module t;
  function [4:0] inv;
    input l;
    reg [4:0] l;
    inv = ~l;
  endfunction
  function [7:0] sub;
    input l, r;
    reg [7:0] l, r;
    sub = l - r;
  endfunction
  task twice;
    input i;
    output o;
    reg [7:0] i;
    reg [8:0] o;
    o = i * 2;
  endtask
  reg [8:0] o;
  initial begin
    twice(8'hc1, o);
    if (inv(32'hab) === 5'h14 && sub(8'h50, 8'h0f) === 8'h41 && o === 9'h182) $display("PASSED");
    else $display("FAILED %h %h %h", inv(32'hab), sub(8'h50, 8'h0f), o);
  end
endmodule
