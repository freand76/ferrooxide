// `$sampled` in a continuous assignment (IEEE 1800-2017 16.9.3): the value from before
// each time step, also of an array element, follows in the next time step in which
// anything happens.
module t;
  reg a = 0;
  reg [3:0] m [2];
  wire w = $sampled(a);
  wire [3:0] e = $sampled(m[1]);
  int ok = 1;
  initial begin
    m[1] = 3;
    #1 a = 1; m[1] = 5;
    #0 if (w !== 0 || e !== 3) ok = 0;
    #1 if (w !== 1 || e !== 5) ok = 0;
    #1 if (ok) $display("PASSED"); else $display("FAILED %b %b", w, e);
  end
endmodule
