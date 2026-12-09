// Unpacked array arguments of real and string elements, and multi-dimensional ones,
// copied in and out element by element, and a fixed-size array given to a dynamic
// array inout (IEEE 1800-2017 13.5, 7.6).
module top;
  int ok = 1;

  function automatic void scale(input real a[2], output real b[2]);
    b[0] = a[0] * 2;
    b[1] = a[1] + 0.25;
  endfunction

  function automatic string cat3(input string s[3]);
    return {s[0], s[1], s[2]};
  endfunction

  task automatic swap_str(inout string s[2]);
    string t = s[0];
    s[0] = s[1];
    s[1] = t;
  endtask

  function automatic int md_sum(input int m[2][3]);
    int r = 0;
    foreach (m[i, j]) r += m[i][j] * (i * 3 + j + 1);
    return r;
  endfunction

  function automatic void md_fill(output byte m[1:0][0:2]);
    foreach (m[i, j]) m[i][j] = byte'(i * 10 + j);
  endfunction

  task automatic grow(inout int d[]);
    foreach (d[i]) d[i] = d[i] * 2;
  endtask

  int fx[3] = '{1, 2, 3};
  real r[2] = '{1.5, -2.0}, r2[2];
  string s[3] = '{"a", "bc", "d"};
  string p[2] = '{"x", "yz"};
  int m[2][3] = '{'{1, 2, 3}, '{4, 5, 6}};
  byte mb[1:0][0:2];

  initial begin
    scale(r, r2);
    if (r2[0] != 3.0 || r2[1] != -1.75) begin $display("FAILED real %f %f", r2[0], r2[1]); ok = 0; end
    if (cat3(s) != "abcd") begin $display("FAILED string in"); ok = 0; end
    swap_str(p);
    if (p[0] != "yz" || p[1] != "x") begin $display("FAILED string inout"); ok = 0; end
    if (md_sum(m) != 1 + 4 + 9 + 16 + 25 + 36) begin $display("FAILED md in %0d", md_sum(m)); ok = 0; end
    md_fill(mb);
    if (mb[1][0] != 10 || mb[1][2] != 12 || mb[0][1] != 1) begin $display("FAILED md out"); ok = 0; end
    grow(fx);
    if (fx[0] != 2 || fx[2] != 6) begin $display("FAILED fixed actual of a dynamic formal"); ok = 0; end
    if (ok) $display("PASSED");
  end
endmodule
