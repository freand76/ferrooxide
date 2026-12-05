// classes used before their declaration in the same scope: a type named through a class
// declared later (`types::t`), a specialization with the default values made before the
// class is declared (the class itself, IEEE 1800-2017 8.25); a method of a static array
// property through a handle (`h.sp.size()`); `cond ? null : h`.
typedef class types;
typedef class cb;
class ev #(type T = int);
  types::kind_t k;
  cb #(T) cbs[$];
  function int first();
    cb #(T) c = cbs[0];
    return c.v;
  endfunction
endclass
class types;
  typedef enum { A, B } kind_t;
endclass
class cb #(type T = int);
  int v = 3;
endclass
class status;
  static bit fields[string];
endclass
class user;
  static status sc = new;
  function int count();
    sc.fields["a"] = 1;
    sc.fields["b"] = 1;
    return sc.fields.exists("a") ? sc.fields.size() : -1;
  endfunction
endclass
module t;
  int errors;
  initial begin
    ev e = new;
    cb c = new;
    cb #(int) c2;
    user u = new;
    e.cbs.push_back(c);
    e.k = types::B;
    c2 = e.first() == 3 ? null : c;
    if (e.k != types::B || e.first() != 3 || c2 != null) begin
      $display("FAIL order: %0d %0d", e.k, e.first());
      errors++;
    end
    if (u.count() != 2) begin
      $display("FAIL static: %0d", u.count());
      errors++;
    end
    if (errors == 0) $display("PASSED");
  end
endmodule
