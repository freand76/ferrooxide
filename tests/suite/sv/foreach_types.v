// foreach (IEEE 1800-2017 12.7.3) over the dimensions of any variable's type: packed
// dimensions of a vector, unpacked then packed ones, skipped dimensions, a string, and
// associative arrays keyed by an enum or a struct (the loop variable has the key's type).
module top;
  typedef enum {RED, GREEN, BLUE} color_t;
  typedef struct packed { int a; byte b; } key_t;
  logic [3:0] v = 4'b1010;
  logic [1:0][2:5] pk;
  byte m [2][0:1];
  string s = "abc";
  int by_color[color_t];
  int by_key[key_t];
  int errors = 0;
  string r;
  int n;
  key_t k;

  task check(input bit ok, input string what);
    if (!ok) begin
      $display("FAILED: %s", what);
      errors++;
    end
  endtask

  initial begin
    r = "";
    foreach (v[i]) r = {r, $sformatf("%0d%b ", i, v[i])};
    check(r == "31 20 11 00 ", "packed vector, from left to right");
    r = "";
    foreach (pk[i, j]) r = {r, $sformatf("%0d%0d ", i, j)};
    check(r == "12 13 14 15 02 03 04 05 ", "two packed dimensions");
    n = 0;
    foreach (m[i, j, b]) n++;
    check(n == 32, "unpacked then packed dimensions");
    n = 0;
    foreach (m[, j]) n += j;
    check(n == 1, "a skipped dimension");
    r = "";
    foreach (s[i]) r = {r, s[i]};
    check(r == "abc", "a string");
    by_color[BLUE] = 3;
    by_color[RED] = 1;
    r = "";
    foreach (by_color[c]) r = {r, c.name(), c.next().name()};
    check(r == "REDGREENBLUERED", "enum keys and their methods");
    k.a = 7;
    k.b = 2;
    by_key[k] = 5;
    n = 0;
    foreach (by_key[x]) n = x.a * 10 + x.b + by_key[x];
    check(n == 77, "struct keys and their members");
    if (errors == 0) $display("PASSED");
  end
endmodule
