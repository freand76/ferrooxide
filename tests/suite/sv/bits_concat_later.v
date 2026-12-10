// $bits of a concatenation in a parameter value, naming variables of the module and of a
// generate block, declared before or after the parameter (IEEE 1800-2017 20.6.2: a constant
// function of the declarations).
module t;
  logic [7:0] a;
  localparam int A = $bits({a, a});
  localparam int C = $bits({2{a, c}});
  logic [2:0] c;
  if (1) begin : g
    logic [4:0] b;
    localparam int B = $bits({a, b, 3'd0});
    localparam int D = $bits({d, b});
    logic [1:0] d;
    initial #1 if (A == 16 && B == 16 && C == 22 && D == 7) $display("PASSED");
      else $display("FAILED %0d %0d %0d %0d", A, B, C, D);
  end
endmodule
