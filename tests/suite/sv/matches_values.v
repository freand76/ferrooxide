// Pattern matching (IEEE 1800-2017 12.6) from the type of any value: an array element, a
// struct member, a property in a method (a pattern variable named like another property),
// members of pattern variables in the body and in a conditional expression, guards.
typedef struct { int f; byte g; } pair_t;
typedef union tagged { void None; pair_t Two; int One; } item_t;

class C;
  item_t it;
  int f = 100;
  function int get();
    case (it) matches
      tagged Two .f: return f.f + f.g;
      tagged One .f &&& f > 5: return f;
      tagged One .*: return -1;
      default: return this.f;
    endcase
  endfunction
endclass

module top;
  item_t arr [3];
  struct { item_t m; int k; } s;
  C c = new;
  int errors = 0;
  int n;

  task check(input int got, input int want, input string what);
    if (got !== want) begin
      $display("FAILED: %s: %0d, want %0d", what, got, want);
      errors++;
    end
  endtask

  initial begin
    arr[0] = tagged None;
    arr[1] = tagged Two '{f: 3, g: 4};
    arr[2] = tagged One 9;
    n = 0;
    if (arr[1] matches tagged Two .p) n = p.f * 10 + p.g;
    check(n, 34, "an array element, a member of the pattern variable");
    n = arr[2] matches tagged One .v &&& v > 1 ? v : -1;
    check(n, 9, "?: of an element with a guard");
    n = arr[1] matches tagged Two .p ? p.g : -1;
    check(n, 4, "?: with a member of the pattern variable");
    s.m = arr[1];
    n = 0;
    case (s.m) matches
      tagged Two '{f: .a, g: .b} &&& a < b: n = a + b;
      default: n = -1;
    endcase
    check(n, 7, "a struct member, a struct pattern with a guard");
    c.it = arr[1];
    check(c.get(), 7, "a property in a method");
    c.it = arr[2];
    check(c.get(), 9, "a guard in a method");
    c.it = tagged One 2;
    check(c.get(), -1, "the item after a failed guard");
    c.it = arr[0];
    check(c.get(), 100, "the default, a property of the same name");
    if (errors == 0) $display("PASSED");
  end
endmodule
