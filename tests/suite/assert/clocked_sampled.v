// Sampled value functions with a clocking event (IEEE 1800-2017 16.9.3) outside assertions:
// `$past(e, n, g, ev)` is the sampled value of e at the n-th tick of ev (where g held)
// strictly before the current time step; $rose/$fell/$stable/$changed compare the sampled
// value with the one at the previous tick. In an assertion of that clock: as without it.
module t;
  reg clk = 0, a = 0, en = 0;
  reg [3:0] v = 0;
  wire rose = $rose(a, @(posedge clk));
  wire fell = $fell(a, @(posedge clk));
  wire stable = $stable(v, @(posedge clk));
  wire [3:0] p1 = $past(v, 1, , @(posedge clk));
  wire [3:0] p2 = $past(v, 2, , @(posedge clk));
  wire [3:0] pg = $past(v, 1, en, @(posedge clk));
  int ok = 1, ticks = 0;
  always #5 clk = ~clk;
  // inputs change on the falling edge
  always @(negedge clk) begin
    v <= v + 1;
    a <= ticks % 3 == 1;
    en <= ticks % 2 == 0;
  end
  // read at the tick, in the same time step: the values from before it
  always @(posedge clk) begin
    ticks <= ticks + 1;
    if ($past(v, 1, , @(posedge clk)) !== (ticks == 0 ? 4'bx : v - 1)) ok = 0;
    // (against the default x at the first tick: changed)
    if ($changed(v, @(posedge clk)) !== 1) ok = 0;
  end
  assert property (@(posedge clk) $stable(clk, @(posedge clk)) || 1);
  initial begin
    // ticks at 5, 15, 25, ...; values at them: v 0, 1, 2, 3, 4, 5; a 0, 1, 0, 0, 1, 0;
    // en 0, 0, 1, 0, 1, 0
    // before the first tick: against the default values (x)
    #2 if (p1 !== 4'bx || rose !== 0 || fell !== 1 || stable !== 0) ok = 0;
    #10 if (p1 !== 4'd0 || p2 !== 4'bx || rose !== 1 || stable !== 0) ok = 0;   // 12
    #10 if (p1 !== 4'd1 || p2 !== 4'd0 || rose !== 0 || fell !== 1) ok = 0;     // 22
    #10 if (fell !== 0 || pg !== 4'd2) ok = 0;                                  // 32
    #10 if (pg !== 4'd2) ok = 0;                                                // 42
    #10 if (pg !== 4'd4 || rose !== 0 || fell !== 1) ok = 0;                    // 52
    #10 if (pg !== 4'd4 || p1 !== 4'd5 || p2 !== 4'd4) ok = 0;                  // 62
    if (ok) $display("PASSED"); else $display("FAILED");
    $finish;
  end
endmodule
