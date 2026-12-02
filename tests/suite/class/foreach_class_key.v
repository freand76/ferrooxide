// foreach over an associative array keyed by a class, in a method: the loop variable is a
// handle, and its properties are arrays to loop over (IEEE 1800-2017 12.7.3)
class P;
  typedef bit edges_t[P];
  protected edges_t m_succ;
  int id;
  extern function int count();
endclass
function int P::count();
  edges_t s2;
  int n = 0;
  foreach (m_succ[s]) s2[s] = 1;
  foreach (s2[s]) foreach (s.m_succ[t]) n += t.id;
  return n;
endfunction
module top;
  initial begin
    P a = new, b = new;
    b.id = 5;
    a.m_succ[b] = 1;
    b.m_succ[b] = 1;
    if (a.count() == 5) $display("PASSED"); else $display("FAILED");
  end
endmodule
