// expected
// $readmemh warns about a word that is not a hexadecimal number (it reads as x) and an
// address that is not one; $writememh's leading comment gives the first address written.
module t;
  reg [7:0] m [0:3];
  integer fd, c;
  string s;
  initial begin
    $readmemh("bad.hex", m, 0, 2);
    $display("%h %h %h", m[0], m[1], m[2]);
    $writememh("out.hex", m, 2, 3);
    fd = $fopen("out.hex", "r");
    c = $fgets(s, fd);
    $write("%s", s);
    $fclose(fd);
  end
endmodule
