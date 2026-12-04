// Assignment patterns typed with an unpacked array, queue or dynamic array type
// (IEEE 1800-2017 10.9.1): elements keep their width, in assignments and as operands of
// == and != (7.4.3, 7.10).
module t;
  typedef int qi_t[$];
  typedef int da_t[];
  typedef byte qb_t[$];
  typedef int fa_t[3];
  qi_t a; da_t d; qb_t b; fa_t c;
  integer errors = 0;
  initial begin
    a = qi_t'{5,6};
    d = da_t'{7,8,9};
    b = qb_t'{8'd3, 8'd200};
    c = fa_t'{5,6,7};
    if ($sformatf("%p %p %p %p", a, d, b, c) != "'{5, 6} '{7, 8, 9} '{3, -56} '{5, 6, 7}") begin
      $display("FAILED: %p %p %p %p", a, d, b, c); errors++;
    end
    if (!(a == qi_t'{5,6}) || a != qi_t'{5,6} || a == qi_t'{5,7}) begin $display("FAILED: queue =="); errors++; end
    if (!(c == fa_t'{5,6,7}) || c != fa_t'{5,6,7} || fa_t'{5,6,8} == c) begin $display("FAILED: array =="); errors++; end
    if (errors == 0) $display("PASSED");
  end
endmodule
