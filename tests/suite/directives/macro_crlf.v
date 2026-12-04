// CRLF line ends: a backslash before one continues the macro (IEEE 1800-2017 22.5.1).
`define LONG(a) \
  if (a == 3) $display("PASSED"); \
  else $display("FAILED");
module t;
  initial begin
    `LONG(3)
  end
endmodule
