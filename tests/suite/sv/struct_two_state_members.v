// The 2-state members of an unpacked struct that also has 4-state members start as 0 and
// hold no x or z (IEEE 1800-2017 7.2: each member has its own type; 6.11.2: 2-state types
// convert x and z to 0), in variables, arrays of structs, nested structs and class
// properties.
typedef struct { int a; logic [3:0] b; bit [2:0] c; } s_t;
typedef struct { s_t in; byte k; logic l; } o_t;

class C;
  s_t p;
endclass

module test;
  s_t s;
  s_t arr[3];
  o_t o;
  logic [31:0] xv;
  integer errors = 0;
  initial begin
    C h = new;
    if (s.a !== 0 || s.c !== 3'b000 || s.b !== 4'bxxxx) errors++;
    s.a = s.a + 1;
    if (s.a !== 1) errors++;
    xv = 'x;
    s.a = xv;
    s.c = 3'bx1z;
    if (s.a !== 0 || s.c !== 3'b010) errors++;
    arr[1].a = arr[1].a + 5;
    arr[2].c = 'x;
    if (arr[0].a !== 0 || arr[1].a !== 5 || arr[2].c !== 0 || arr[2].b !== 4'bxxxx) errors++;
    if (o.in.a !== 0 || o.k !== 0 || o.l !== 1'bx) errors++;
    o.k = 8'bxx001100;
    if (o.k !== 12) errors++;
    if (h.p.a !== 0 || h.p.b !== 4'bxxxx) errors++;
    h.p.a = h.p.a + 1;
    h.p.c = xv;
    if (h.p.a !== 1 || h.p.c !== 0) errors++;
    if (errors == 0) $display("PASSED");
    else $display("FAILED %0d", errors);
  end
endmodule
