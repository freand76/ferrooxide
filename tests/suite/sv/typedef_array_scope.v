// The unpacked dimensions of an array typedef are those of its declaration (IEEE 1800-2017
// 6.18): their names are resolved where the typedef is declared, not where it is used; a
// declarator's own dimensions are outer to the type's (7.4.5: `arr_t b[2]` is `int b[2][3]`).
package p;
  localparam int N = 3;
  typedef int arr_t[N];
  typedef logic [7:0] q_t[$];
endpackage

module t;
  localparam int N = 5;
  p::arr_t a;
  p::arr_t b[2];
  p::q_t q;
  int errors = 0;

  initial begin
    if ($size(a) != 3) begin
      $display("FAILED: $size(a) = %0d", $size(a));
      errors++;
    end
    if ($size(b) != 2 || $size(b, 2) != 3) begin
      $display("FAILED: b has %0d x %0d elements", $size(b), $size(b, 2));
      errors++;
    end
    a[2] = 7;
    b[1][2] = 9;
    if (a[2] != 7 || b[1][2] != 9) begin
      $display("FAILED: elements %0d %0d", a[2], b[1][2]);
      errors++;
    end
    q.push_back(8'h12);
    q.push_back(8'h34);
    if (q.size() != 2 || q[1] != 8'h34) begin
      $display("FAILED: queue of %0d", q.size());
      errors++;
    end
    if (errors == 0) $display("PASSED");
  end
endmodule
