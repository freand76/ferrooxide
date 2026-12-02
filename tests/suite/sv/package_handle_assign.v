// Assignments to members, properties and elements of package variables (`P::s.a = x`,
// `P::h.x = x`, `P::arr[i] = x`).
package P;
  typedef struct { int a; int b; } s_t;
  s_t s;
  class C;
    int x;
  endclass
  C h = new;
  int arr[4];
endpackage
module t;
  initial begin
    P::s.a = 3;
    P::s.b = 4;
    P::h.x = 5;
    P::arr[2] = 7;
    if (P::s.a !== 3 || P::s.b !== 4 || P::h.x !== 5 || P::arr[2] !== 7) $display("FAILED");
    else $display("PASSED");
  end
endmodule
