// Queues, dynamic and associative arrays as members of unpacked structs (IEEE 1800-2017
// 7.2): a struct is a value, so a copy of it has its own arrays.
typedef struct { string arg; string args[$]; int unsigned used; } pa_t;

class C;
  pa_t p;
  static pa_t sq[$];
  function void add(string a);
    pa_t x;
    x.arg = a;
    x.args.push_back({a, "1"});
    x.args.push_back({a, "2"});
    sq.push_back(x);
  endfunction
endclass

module t;
  typedef struct { int n = 4; int v[$]; } in_t;
  typedef struct { in_t i; byte k; } out_t;
  typedef struct { byte b; int m[string]; int d[]; } s2_t;
  pa_t a, b;
  pa_t q[$];
  in_t arr[2];
  out_t o, o2;
  s2_t c;
  C h;
  int errors = 0;

  function automatic pa_t mk(string s);
    pa_t r;
    r.arg = s;
    r.args.push_back(s);
    return r;
  endfunction

  function automatic int cnt(pa_t v);
    v.args.push_back("z");
    return v.args.size();
  endfunction

  task check(bit ok, string what);
    if (!ok) begin
      $display("FAILED: %s", what);
      errors++;
    end
  endtask

  initial begin
    a.args.push_back("one");
    a.args.push_back("two");
    b = a;
    b.args.push_back("three");
    b.args[0] = "uno";
    check(a.args.size() == 2 && b.args.size() == 3, "copy sizes");
    check(a.args[0] == "one" && b.args[0] == "uno" && b.args[$] == "three", "copy elements");
    q.push_back(a);
    q[0].args.push_back("more");
    check(q[0].args.size() == 3 && a.args.size() == 2 && q[0].args[2] == "more", "struct in a queue");
    foreach (b.args[i]) check(b.args[i] == (i == 0 ? "uno" : i == 1 ? "two" : "three"), "foreach");
    c.m["k"] = 5;
    c.d = new[3];
    c.d[1] = 7;
    check(c.m.num() == 1 && c.m["k"] == 5 && c.d.size() == 3 && c.d[1] == 7, "assoc and dynamic members");
    a.args = {"p", "q", "r"};
    check(a.args.size() == 3 && a.args[$] == "r", "assigned array");
    a.args.delete();
    check(a.args.size() == 0, "delete");
    h = new;
    h.p.args.push_back("cp");
    check(h.p.args.size() == 1 && h.p.args[0] == "cp", "class property");
    h.add("a");
    h.add("b");
    check(C::sq.size() == 2 && C::sq[1].args[1] == "b2" && C::sq[0].args[0] == "a1", "static queue of structs");
    a = mk("m");
    check(a.arg == "m" && a.args.size() == 1 && a.args[0] == "m", "function result");
    check(cnt(a) == 2 && a.args.size() == 1, "argument copy");
    b = '{arg: "pat", args: '{"x", "y"}, used: 3};
    check(b.arg == "pat" && b.args.size() == 2 && b.args[1] == "y" && b.used == 3, "pattern");
    b.args = a.args;
    a.args[0] = "changed";
    check(b.args[0] == "m" && a.args[0] == "changed", "array copy");
    arr[1].v.push_back(10);
    arr[1].v.push_front(9);
    check(arr[0].v.size() == 0 && arr[1].v.size() == 2 && arr[1].v[0] == 9 && arr[1].n == 4, "array of structs");
    o.i.v = '{1, 2, 3};
    o2 = o;
    o2.i.v.reverse();
    check(o.i.v[0] == 1 && o2.i.v[0] == 3 && o.i.v.sum() == 6 && o.i.n == 4, "nested struct");
    check(o2.i.v.pop_back() == 1 && o2.i.v.size() == 2 && o.i.v.size() == 3, "pop");
    if (errors == 0) $display("PASSED");
  end
endmodule
