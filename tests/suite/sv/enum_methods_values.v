// Enum methods of any enum value (IEEE 1800-2017 6.19.5): elements of fixed,
// queue and associative key arrays, struct members, method results, the
// iterator of `with`, chained calls, counts known only at run time, and
// .name() as a string (its methods, its text in %s).
typedef enum logic [1:0] {IDLE, RUN = 2, STOP} st_t;

class P;
  st_t s = RUN;
  function st_t status();
    return s;
  endfunction
endclass

module top;
  typedef struct { st_t m; } S;
  S x;
  st_t arr[3];
  st_t q[$];
  int cnt[st_t];
  int idx[$];
  P p = new;
  int n = 1;
  int errors = 0;
  string str;

  task check(input bit ok, input string what);
    if (!ok) begin
      $display("FAILED: %s", what);
      errors++;
    end
  endtask

  initial begin
    x.m = STOP;
    arr = '{IDLE, RUN, STOP};
    q = '{STOP, IDLE};
    check(arr[1].name() == "RUN", "element of a fixed array");
    check(arr[n].prev(2) == STOP, "element, run-time index");
    check(q[0].name == "STOP" && q[1].next() == RUN, "queue elements");
    check(x.m.name() == "STOP" && x.m.num() == 3, "struct member");
    check(x.m.next(n).name() == "IDLE", "chained, run-time count");
    check(x.m.prev(n + 1) == IDLE, "prev, run-time count");
    check(p.status().next(n).name() == "STOP", "method result, chained");
    check(p.s.next().name() == "STOP", "class property, chained");
    check(x.m.name().len() == 4 && arr[0].name().len() == 4, "string method of name()");
    idx = arr.find_index with (item.name() == "STOP");
    check(idx.size() == 1 && idx[0] == 2, "iterator of a fixed array");
    idx = q.find_index with (item.name == "IDLE");
    check(idx.size() == 1 && idx[0] == 1, "iterator of a queue");
    cnt[RUN] = 1;
    cnt[STOP] = 2;
    str = "";
    foreach (cnt[k]) str = {str, $sformatf("%s=%0d ", k.name(), cnt[k])};
    check(str == "RUN=1 STOP=2 ", "associative array key");
    str = $sformatf("[%s]", arr[1].name());
    check(str == "[RUN]", "%s of name()");
    if (errors == 0) $display("PASSED");
  end
endmodule
