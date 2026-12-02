// Key types of associative arrays (IEEE 1800-2017 7.8): signed and unsigned vectors, a
// string, an enum, a key type named in a package typedef that is used outside the package
// (the key type is the package's), and foreach over each (the loop variable has the key's
// type, 7.8.1 and 12.7.3).
package p;
  typedef logic [2:0] k_t;
  typedef enum { A, B, C } e_t;
  typedef int m_t[k_t];
  typedef string n_t[e_t];
endpackage

module t;
  integer errors = 0;
  int sb[byte];
  int ub[bit [3:0]];
  int ss[string];
  p::m_t m;
  p::n_t n;
  initial begin
    int sum;
    string keys;
    sb[-1] = 1; sb[5] = 2; sb[-128] = 3;
    sum = 0;
    // (signed keys: in signed order)
    foreach (sb[k]) begin
      sum = sum * 10 + sb[k];
      if (k == -1 && $bits(k) != 8) errors++;
    end
    if (sum != 312) begin $display("FAILED: byte keys %0d", sum); errors++; end
    ub[20] = 7;
    if (!ub.exists(4) || ub[4] != 7 || ub.num() != 1) begin $display("FAILED: bit [3:0] keys"); errors++; end
    ss["b"] = 2; ss["a"] = 1;
    keys = "";
    foreach (ss[s]) keys = {keys, s};
    if (keys != "ab") begin $display("FAILED: string keys %s", keys); errors++; end
    // a 3-bit key: 9 is 1
    m[9] = 5; m[3] = 6;
    if (m.num() != 2 || m[1] != 5) begin $display("FAILED: package key type"); errors++; end
    foreach (m[k]) if ($bits(k) != 3) begin $display("FAILED: package key loop variable"); errors++; end
    n[p::C] = "c"; n[p::A] = "a";
    keys = "";
    foreach (n[e]) keys = {keys, e.name()};
    if (keys != "AC") begin $display("FAILED: enum keys %s", keys); errors++; end
    if (errors == 0) $display("PASSED");
  end
endmodule
