// expected
// Macro formal arguments are not replaced inside string literals of the macro text, only
// inside `" ... `" (IEEE 1800-2017 22.5.1); a comment in an actual argument is no part of it
// (a comma in it does not split); non-ASCII characters in strings keep their UTF-8 bytes.
`define M(x) $display("x=%0d", x);
`define Q(x) $display(`"x=%0d`", x);
module t;
  initial begin
    `M(7)
    `Q(8)
    `M(1 /* , */ )
    `M(2 // a comment, with a comma
    )
    $display("héllo %0d", $bits("é"));
  end
endmodule
