// args: dpi_struct.c
// Unpacked struct arguments of imported and exported DPI-C subroutines: a pointer to a C
// struct of the members in their annex H types, naturally aligned (nested structs too),
// and arrays of structs.
module top;
  typedef struct { int x; real y; } inner_t;
  typedef struct {
    byte c;
    int i;
    bit b;
    logic l;
    real r;
    shortreal f;
    bit [39:0] v;
    logic [3:0] lv;
    string s;
    inner_t in;
    longint q;
  } rec_t;
  typedef struct { shortint a; byte b; } small_t;

  import "DPI-C" function int c_check(input rec_t r);
  import "DPI-C" function void c_change(inout rec_t r);
  import "DPI-C" function int c_sum(input small_t v[3]);
  import "DPI-C" context function int c_call_export();
  export "DPI-C" function sv_inner;

  function int sv_inner(input inner_t p, output inner_t q);
    q.x = p.x * 2;
    q.y = p.y * 2;
    return p.x + 1;
  endfunction

  int ok = 1;
  rec_t r;
  small_t sm[3];

  task check(input bit cond, input string what);
    if (!cond) begin
      $display("FAILED %s", what);
      ok = 0;
    end
  endtask

  initial begin
    r = '{c: -3, i: 100000, b: 1, l: 1'bx, r: 2.5, f: 0.5, v: 40'h12_89ab_cdef, lv: 4'b101z, s: "hi", in: '{7, -1.0}, q: -2};
    check(c_check(r) == 1, "input struct");
    c_change(r);
    check(r.c == -2 && r.i == 200000 && r.b == 0 && r.l === 1'bz && r.r == 4.0 && r.f == 1.5, "inout scalars");
    check(r.v == 40'hff_0000_0001 && r.lv === 4'b0011 && r.s == "C" && r.in.x == 8 && r.in.y == 0.25 && r.q == 64'd1 << 40, "inout vectors, string, nested");
    sm[0] = '{1, 2};
    sm[1] = '{3, 4};
    sm[2] = '{5, 6};
    check(c_sum(sm) == 12 + 34 + 56, "array of structs");
    check(c_call_export() == 1, "export with structs");
    if (ok) $display("PASSED");
  end
endmodule
