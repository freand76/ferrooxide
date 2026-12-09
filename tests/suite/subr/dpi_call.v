// args: dpi_call.c
// Calls of imported DPI-C functions and tasks compiled from C code given on the command
// line: arguments and results of each C type of IEEE 1800-2017 H.7.4, outputs and inouts
// by pointer, packed vectors as svBitVecVal/svLogicVecVal chunks.
module top;
  import "DPI-C" function int c_add(input int a, input int b);
  import "DPI-C" pure function byte c_byte(input byte a);
  import "DPI-C" function shortint c_short(input shortint a);
  import "DPI-C" function longint c_long(input longint a);
  import "DPI-C" function real c_real(input real a, input int k, input real b);
  import "DPI-C" function shortreal c_short_real(input shortreal a);
  import "DPI-C" function bit c_bit(input bit a);
  import "DPI-C" function logic c_logic(input logic a);
  import "DPI-C" function void c_outs(input int a, output int b, output real r, output byte c, output logic l);
  import "DPI-C" task c_inout(inout int a);
  import "DPI-C" function int c_strlen(input string s);
  import "DPI-C" function string c_str(input int k);
  import "DPI-C" function void c_str_out(output string s);
  import "DPI-C" function chandle c_handle(input chandle p);
  import "DPI-C" function void c_vec(input bit [69:0] a, output bit [69:0] b);
  import "DPI-C" function void c_lvec(input logic [3:0] a, output logic [3:0] b);
  import "DPI-C" function bit c_bitsel(input bit [63:0] a, input int i);
  import "DPI-C" context function void c_print(input int k);
  import "DPI-C" c_add = function int add2(input int a, input int b);
  import "DPI-C" function int c_many(input int a, b, c, d, e, f, g, h, input real x, input int i);

  int ok = 1;
  int i;
  real r;
  byte c;
  logic l;
  string s;
  chandle h;
  bit [69:0] v;
  logic [3:0] lv;

  task check(input bit cond, input string what);
    if (!cond) begin
      $display("FAILED %s", what);
      ok = 0;
    end
  endtask

  initial begin
    check(c_add(2, 40) == 42, "int");
    check(add2(-5, 3) == -2, "c_name");
    check(c_byte(-128) == 127, "byte");
    check(c_short(-300) == -600, "shortint");
    check(c_long(64'sd1 << 40) == 3 * (64'sd1 << 40), "longint");
    check(c_real(1.5, 3, 0.25) == 4.75, "real");
    check(c_short_real(3.0) == 1.5, "shortreal");
    check(c_bit(0) == 1 && c_bit(1) == 0, "bit");
    check(c_logic(1'bx) === 1'bz && c_logic(1'b1) === 1'b1, "logic");
    c_outs(7, i, r, c, l);
    check(i == 8 && r == 1.75 && c == 7 && l === 1'bx, "outputs");
    i = 4;
    c_inout(i);
    check(i == 40, "inout");
    check(c_strlen("hello") == 5 && c_strlen("") == 0, "string in");
    check(c_str(1) == "yes" && c_str(0) == "no", "string result");
    c_str_out(s);
    check(s == "from C", "string out");
    h = c_handle(null);
    check(h != null, "chandle");
    v = {6'h2a, 32'h1234_5678, 32'h0000_00ff};
    c_vec(v, v);
    check(v == {6'h0a, 32'h1234_5679, 32'hffff_ff00}, "bit vector");
    lv = 4'b10x1;
    c_lvec(lv, lv);
    check(lv === 4'b10xx, "logic vector");
    check(c_bitsel(64'h8000_0000_0000_0000, 63) == 1 && c_bitsel(64'h1, 1) == 0, "svGetBitselBit");
    check(c_many(1, 2, 3, 4, 5, 6, 7, 8, 9.0, 10) == 55, "many arguments");
    $display("before C");
    c_print(5);
    $display("after C");
    if (ok) $display("PASSED");
  end
endmodule
