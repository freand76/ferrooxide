// A fixed-size array of unpacked structs as a class property (IEEE 1800-2017 7.4, 8.4):
// members of its elements read and written at constant and run-time indexes, whole
// elements copied, members starting at their types' defaults (x, 0, the empty string), a
// rand one randomized member by member under constraints (18.4).
typedef struct {
  logic [7:0] a;
  bit [3:0] b;
  string s;
} rec_t;
typedef struct {
  rand bit [3:0] lo;
  rand bit [3:0] hi;
  bit [3:0] fixed;
} pair_t;
class C;
  rec_t r[3];
  rand pair_t p[4];
  constraint k { foreach (p[i]) p[i].lo < p[i].hi; p[2].lo == 5; }
endclass
module t;
  C c = new;
  rec_t x;
  int bad = 0;
  initial begin
    if (c.r[1].a !== 8'bx || c.r[2].b !== 0 || c.r[0].s != "") bad++;
    c.r[0].a = 8'h12;
    c.r[1].b = 4'h7;
    c.r[2].s = "two";
    for (int i = 0; i < 3; i++) c.r[i].a[0] = 1'b1;
    if (c.r[0].a !== 8'h13 || c.r[1].a !== 8'bxxxxxxx1 || c.r[1].b !== 4'h7 || c.r[2].s != "two") bad++;
    x = c.r[2];
    c.r[0] = x;
    if (c.r[0].s != "two" || c.r[0].a !== c.r[2].a) bad++;
    foreach (c.p[i]) c.p[i].fixed = i;
    repeat (10) begin
      if (!c.randomize()) bad++;
      foreach (c.p[i]) begin
        if (c.p[i].lo >= c.p[i].hi || c.p[i].fixed != i) bad++;
      end
      if (c.p[2].lo != 5) bad++;
    end
    if (bad == 0) $display("PASSED");
    else $display("FAILED: %0d", bad);
  end
endmodule
