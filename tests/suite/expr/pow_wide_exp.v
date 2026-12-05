// `**` with an exponent wider than 64 bits (IEEE 1800-2017 11.4.3): all its bits count,
// and a negative signed exponent of any width takes the rules for negative exponents.
module t;
  reg [99:0] e;
  reg signed [99:0] se;
  reg [7:0] r, three = 3;
  reg signed [7:0] sr, m1 = -1, two = 2;
  integer errors = 0;
  initial begin
    e = 100'h1_0000_0000_0000_0000; // 2**64
    r = three ** e;                  // 3**(2**64) mod 256 = 1
    if (r !== 8'd1) begin $display("FAILED 3**2**64: %0d", r); errors++; end
    r = two ** e;                    // 0 at 8 bits
    if (r !== 8'd0) begin $display("FAILED 2**2**64: %0d", r); errors++; end
    e = e + 1;
    r = three ** e;                  // 3
    if (r !== 8'd3) begin $display("FAILED 3**(2**64+1): %0d", r); errors++; end
    se = -100'sd3;
    sr = m1 ** se;                   // -1 ** odd negative = -1
    if (sr !== -8'sd1) begin $display("FAILED -1**-3: %0d", sr); errors++; end
    sr = two ** se;                  // 0
    if (sr !== 8'sd0) begin $display("FAILED 2**-3: %0d", sr); errors++; end
    if (errors == 0) $display("PASSED");
  end
endmodule
