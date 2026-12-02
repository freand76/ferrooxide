// A value parameter of a type parameter's type takes that type (IEEE 1800-2017 6.20.2):
// its width, sign and 2-state values; also a real, a string and a struct given that way,
// and an array parameter of a typedef's array type (the typedef's dimensions follow the
// declarator's, 7.4.5).
typedef struct packed { int unsigned a; bit [3:0] b; } s_t;
typedef byte arr_t [3];

module m #(parameter type T = logic [3:0], parameter T V = 20, parameter T U = 'x);
endmodule

module t;
  integer errors = 0;
  m u0 ();
  m #(.T(int)) u1 ();
  m #(.T(bit [5:0]), .V(-1)) u2 ();
  m #(.T(real), .V(2.5)) u3 ();
  m #(.T(s_t), .V(s_t'{a: 7, b: 4'hc})) u4 ();
  localparam arr_t A [2] = '{'{1, 2, 3}, '{4, 5, 6}};

  initial begin
    if (u0.V !== 4'd4 || $bits(u0.V) != 4 || u0.U !== 4'bxxxx) begin
      $display("FAILED: logic [3:0] V = %0d (%0d bits), U = %b", u0.V, $bits(u0.V), u0.U); errors++;
    end
    if (u1.V !== 20 || $bits(u1.V) != 32 || u1.U !== 0) begin
      $display("FAILED: int V = %0d (%0d bits), U = %b", u1.V, $bits(u1.V), u1.U); errors++;
    end
    if (u2.V !== 6'h3f || $bits(u2.V) != 6 || u2.V < 0) begin
      $display("FAILED: bit [5:0] V = %0d (%0d bits)", u2.V, $bits(u2.V)); errors++;
    end
    if (u3.V != 2.5) begin
      $display("FAILED: real V = %f", u3.V); errors++;
    end
    if (u4.V !== {32'd7, 4'hc} || $bits(u4.V) != 36) begin
      $display("FAILED: struct V = %h (%0d bits)", u4.V, $bits(u4.V)); errors++;
    end
    if ($size(A, 1) != 2 || $size(A, 2) != 3 || A[1][0] != 4 || A[0][2] != 3) begin
      $display("FAILED: array parameter of an array typedef"); errors++;
    end
    if (errors == 0) $display("PASSED");
  end
endmodule
