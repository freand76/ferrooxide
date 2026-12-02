// pattern matching: case matches with guards and a default, if with &&&, ?: with matches
typedef struct { int f; byte g; } pair_t;
typedef union tagged { void None; pair_t Two; int One; } item_t;
module top;
  item_t x;
  int n;
  initial begin
    priority case (x) matches
      tagged Two '{f: .a, g: .*} &&& a > 1: n = a;
      tagged One .v: n = v;
      tagged None: n = 0;
    endcase
    case (x) matches
      tagged One 5: n = 5;
      default: n = -1;
    endcase
    if (x matches tagged Two .p &&& p.f == 3) n = p.g;
    else n = 0;
    n = x matches tagged One .v ? v : -1;
  end
endmodule
