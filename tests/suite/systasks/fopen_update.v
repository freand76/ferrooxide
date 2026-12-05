// $fopen with "w+", "r+" and "a+" (IEEE 1800-2017 21.3.1): the file can be read and
// written through one descriptor; "a+" writes at the end.
module t;
  integer fd, c, errors = 0;
  string s;
  initial begin
    fd = $fopen("fopen_update.txt", "w+");
    $fwrite(fd, "abc\n");
    $rewind(fd);
    c = $fgets(s, fd);
    if (s != "abc\n") begin $display("FAILED w+: '%s'", s); errors++; end
    $fclose(fd);
    fd = $fopen("fopen_update.txt", "r+");
    $fwrite(fd, "X");
    c = $fgetc(fd);
    if (c != "b") begin $display("FAILED r+: %0d", c); errors++; end
    $fclose(fd);
    fd = $fopen("fopen_update.txt", "a+");
    c = $fgetc(fd);
    if (c != "X") begin $display("FAILED a+ read: %0d", c); errors++; end
    $fwrite(fd, "de\n");
    $fclose(fd);
    fd = $fopen("fopen_update.txt", "r");
    c = $fgets(s, fd);
    if (s != "Xbc\n") begin $display("FAILED line 1: '%s'", s); errors++; end
    c = $fgets(s, fd);
    if (s != "de\n") begin $display("FAILED line 2: '%s'", s); errors++; end
    $fclose(fd);
    if (errors == 0) $display("PASSED");
  end
endmodule
