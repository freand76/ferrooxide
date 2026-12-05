// a parameterized class named with its default parameter values, also inside its own body
// (`this_type`), is the class itself (IEEE 1800-2017 8.25); a class named only in the body
// of a parameterized class nobody uses is not used; and a class first used after a virtual
// call that could reach it was compiled is still reached by that call.
class item; int v = 5; endclass
class base;
  virtual function base create(); return null; endfunction
  virtual function int f(); return 1; endfunction
endclass
class holder #(type IMP = int);
  IMP m;
  function new(IMP m); this.m = m; endfunction
endclass
class seqr #(type REQ = item, type RSP = REQ) extends base;
  typedef seqr #(REQ, RSP) this_type;
  holder #(this_type) e;
  extern function new();
endclass
function seqr::new();
  e = new(this);
endfunction
class C extends seqr; endclass
// (with its default, `first = new` is no valid code: the class must stay unused)
class pair #(type T1 = int) extends base;
  typedef pair #(T1) this_type;
  T1 first;
  function new(); first = new; endfunction
  virtual function base create(); this_type t = new; return t; endfunction
endclass
// (nobody uses it: `pair #(T)` with T = int is not a use of `pair`)
class cmp #(type T = int);
  pair #(T) p;
endclass
class P #(int N = 7) extends base;
  virtual function int f(); return N; endfunction
endclass
module t;
  base b, b2;
  int errors;
  initial begin
    C c = new;
    seqr #(item, item) s = c;
    seqr s2 = s;
    pair #(item) p = new;
    if (c.e.m != c || s2 != c) begin
      $display("FAIL this_type");
      errors++;
    end
    b = p;
    b = b.create();
    if (p.first.v != 5 || b == null) begin
      $display("FAIL pair");
      errors++;
    end
    // (P is first used below, after this call)
    #1 if (b2.f() != 7) begin
      $display("FAIL late class: %0d", b2.f());
      errors++;
    end
    if (errors == 0) $display("PASSED");
  end
  initial begin
    P q = new;
    b2 = q;
  end
endmodule
