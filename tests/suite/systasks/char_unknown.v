// %c takes x and z bits as 0, as %s does (IEEE 1800-2017 21.2.1.2 leaves them open).
module t;
  reg [7:0] c = 8'b0100_000x; // "@" with an unknown bit 0
  initial begin
    if ($sformatf("%c", c) == "@" && $sformatf("%s", c) == "@") $display("PASSED");
    else $display("FAILED: '%c' '%s'", c, c);
  end
endmodule
