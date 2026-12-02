// type parameter values compared with types (IEEE 1800-2017 6.22.1, 6.23): through
// typedefs, of struct, enum and class types, with dimensions; a case on a type; class
// specializations by the same type written differently are one class (8.25)
package p;
  typedef struct packed { logic [3:0] a; } s_t;
  typedef enum logic [1:0] { X, Y } e_t;
  typedef enum logic [1:0] { X2, Y2 } e2_t;
endpackage

class K; endclass
typedef K k_alias;

class Box #(type T = int);
  static int count;
  function new(); count++; endfunction
endclass

module chk #(parameter type T = int) (output logic [7:0] r);
  typedef p::s_t s_alias;
  initial begin
    r = 0;
    if (type(T) == type(p::s_t)) r[0] = 1;
    if (type(T) == type(s_alias)) r[1] = 1;
    if (type(T) == type(p::e_t)) r[2] = 1;
    if (type(T) == type(p::e2_t)) r[3] = 1;
    if (type(T) == type(logic [3:0])) r[4] = 1;
    if (type(T) == type(bit [3:0])) r[5] = 1;
    if (type(T) == type(K)) r[6] = 1;
    case (type(T))
      type(int): r[7] = 1;
      default: ;
    endcase
  end
endmodule

module t;
  integer errors = 0;
  logic [7:0] r1, r2, r3, r4, r5, r6;
  chk #(.T(p::s_t)) c1(r1);
  chk #(.T(p::e_t)) c2(r2);
  chk #(.T(logic [3:0])) c3(r3);
  chk #(.T(k_alias)) c4(r4);
  chk c5(r5);
  chk #(.T(bit signed [31:0])) c6(r6);

  task check(int line, logic [7:0] got, logic [7:0] want);
    if (got !== want) begin
      $display("FAILED line %0d: %b, want %b", line, got, want);
      errors++;
    end
  endtask

  initial begin
    Box #(K) a;
    Box #(k_alias) b;
    a = new;
    b = a;                       // Box #(K) and Box #(k_alias) are one class
    b = new;
    #1;
    check(`__LINE__, r1, 8'b0000_0011);
    check(`__LINE__, r2, 8'b0000_0100);
    check(`__LINE__, r3, 8'b0001_0000);
    check(`__LINE__, r4, 8'b0100_0000);
    check(`__LINE__, r5, 8'b1000_0000);
    check(`__LINE__, r6, 8'b0000_0000);
    if (Box#(K)::count != 2) begin $display("FAILED line %0d: %0d", `__LINE__, Box#(K)::count); errors++; end
    if (errors == 0) $display("PASSED");
  end
endmodule
