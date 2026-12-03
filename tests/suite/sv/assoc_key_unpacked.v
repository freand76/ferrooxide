// Associative arrays with unpacked struct keys (IEEE 1800-2017 7.8.1: keys of other
// user-defined types; equal keys are equal values, the order is arbitrary but
// consistent): string members compare by contents, array members by their elements; an
// assignment pattern key has the key type; a key with x bits is invalid; first/next give
// the key with arrays of its own; also as a class property.
typedef struct { byte b; string s; logic [99:0] w; } k_t;
typedef struct { byte b; int i[*]; int q[$]; } a_t;

class M;
  int by[k_t];
endclass

module t;
  integer errors = 0;
  int ka[k_t];
  int aa[a_t];
  k_t k, k2;
  a_t a, a2, it;
  M m;
  integer n;
  task check(input integer line, input bit ok);
    if (!ok) begin
      $display("FAILED line %0d", line);
      errors = errors + 1;
    end
  endtask
  initial begin
    k.b = 1; k.s = "ab"; k.w = 100'h1_0000_0000_0000_0005;
    ka[k] = 10;
    k2 = k;
    k2.s = {"a", "b"};
    check(`__LINE__, ka.exists(k2) && ka[k2] == 10);
    k2.w = 5;
    check(`__LINE__, !ka.exists(k2));
    ka[k2] = 20;
    ka['{2, "q", 100'h1}] = 30;
    check(`__LINE__, ka.num() == 3 && ka['{2, "q", 100'h1}] == 30);
    n = 0;
    foreach (ka[i]) begin
      check(`__LINE__, ka[i] == (i.b == 2 ? 30 : i.w == 5 ? 20 : 10));
      n++;
    end
    check(`__LINE__, n == 3);
    k2.w = 'x;
    check(`__LINE__, !ka.exists(k2));

    a.b = 1; a.i[3] = 4; a.q.push_back(9);
    aa[a] = 10;
    a2.b = 1; a2.q = '{9}; a2.i[3] = 4;
    check(`__LINE__, aa.exists(a2) && aa[a2] == 10);
    a2.i[3] = 5;
    check(`__LINE__, !aa.exists(a2));
    aa[a2] = 20;
    a.q.delete();
    aa[a] = 30;
    check(`__LINE__, aa.num() == 3);
    n = 0;
    foreach (aa[i]) begin
      check(`__LINE__, aa[i] == (i.i[3] == 5 ? 20 : i.q.size() == 0 ? 30 : 10));
      n++;
    end
    check(`__LINE__, n == 3);
    check(`__LINE__, aa.first(it) == 1);
    it.i[3] = 77;
    void'(aa.first(a2));
    check(`__LINE__, a2.i[3] != 77 && aa.exists(a2));

    m = new;
    m.by[k] = 1;
    m.by['{3, "z", 0}] = 2;
    check(`__LINE__, m.by.num() == 2 && m.by[k] == 1 && m.by['{3, "z", 0}] == 2);
    if (errors == 0) $display("PASSED");
  end
endmodule
