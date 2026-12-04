// An enum input port connected to an element of an array of that enum (IEEE 1800-2017
// 6.19.3): inside, the port is of the enum type.
typedef enum logic [1:0] { A, B, C } e_t;
module m (input logic clk, input e_t code, output e_t r);
  always_ff @(posedge clk) r <= code;
endmodule
module t;
  logic clk = 0;
  e_t mc [2], r;
  m u (clk, mc[1], r);
  initial begin
    mc[1] = C;
    #1 clk = 1;
    #1 if (r == C && r.name() == "C") $display("PASSED"); else $display("FAILED %s", r.name());
  end
endmodule
