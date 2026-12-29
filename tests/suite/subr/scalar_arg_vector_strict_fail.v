// flags: -gio-range-error
// exit: 1
// With -gio-range-error the two declarations of an argument must have the same range (IEEE
// 1364-2005 10.2.1, 12.3.3).
module t;
  function [4:0] inv;
    input l;
    reg [4:0] l;
    inv = ~l;
  endfunction
  initial $display("PASSED %h", inv(5'd1));
endmodule
