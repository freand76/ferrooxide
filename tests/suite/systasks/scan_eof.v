// $fscanf/$sscanf return EOF (-1) when the input ends before the first conversion, also
// after white space or matched literal text (IEEE 1800-2017 21.3.4.3, as C's scanf).
module t;
  integer fd, r, x, errors = 0;
  initial begin
    fd = $fopen("scan_eof.txt", "r");
    r = $fscanf(fd, "%d", x);
    if (r != 1 || x != 12) begin $display("FAILED first: %0d %0d", r, x); errors++; end
    r = $fscanf(fd, "%d", x);       // only "\n" left
    if (r != -1) begin $display("FAILED trailing newline: %0d", r); errors++; end
    $fclose(fd);
    r = $sscanf("   ", "%d", x);
    if (r != -1) begin $display("FAILED white space: %0d", r); errors++; end
    r = $sscanf("a", "a%d", x);
    if (r != -1) begin $display("FAILED literal: %0d", r); errors++; end
    r = $sscanf("b", "a%d", x);     // a matching failure, not the end: 0
    if (r != 0) begin $display("FAILED mismatch: %0d", r); errors++; end
    r = $sscanf("5", "%d %d", x, x); // one conversion before the end: 1
    if (r != 1) begin $display("FAILED partial: %0d", r); errors++; end
    if (errors == 0) $display("PASSED");
  end
endmodule
