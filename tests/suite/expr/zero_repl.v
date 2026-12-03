// A replication with a zero count adds nothing to a concatenation and is ignored: its
// operands are not evaluated (IEEE 1800-2017 11.4.12.1).
module test;
  parameter N = 0;
  reg [11:0] r;
  wire [3:0] a = 4'h5;
  integer calls = 0;
  function [3:0] f(input [3:0] v);
    begin
      calls = calls + 1;
      f = v;
    end
  endfunction
  initial begin
    #1 r = {{N{1'b1}}, a, {2{a, {N{1'b0}}}}};
    r[3:0] = {{0{f(a)}}, a};
    r[7:4] = {{N{f(a), {0{f(a)}}}}, a};
    if (r === 12'h555 && $bits({a, {N{a}}}) == 4 && calls == 0) $display("PASSED");
    else $display("FAILED %h %0d", r, calls);
  end
endmodule
