// expected
// A sampled value in illegal_bins is a run-time error and counts in no bin
// (IEEE 1800-2017 19.5.6); automatic bins of a wide value (19.5.3) and
// without the ignored values (19.5.5).
module top;
  logic [7:0] a;
  logic [99:0] w;
  covergroup cg;
    A: coverpoint a { bins ok[] = {[0:3]}; illegal_bins bad = {[200:255]}; }
  endgroup
  covergroup cw;
    // 64 bins of 2**94 values each
    W: coverpoint w;
  endgroup
  logic [1:0] q;
  covergroup cq;
    // bins 0, 1 and 2
    Q: coverpoint q { ignore_bins i = {3}; }
  endgroup
  cq y = new;
  cg c = new;
  cw x = new;
  initial begin
    a = 1; c.sample();
    #1 a = 250; c.sample();
    $display("A %0.2f", c.get_inst_coverage());
    w = 0; x.sample();
    w = {1'b1, 99'b0}; x.sample();
    w = 'x; x.sample();
    $display("W %0.4f", x.get_inst_coverage());
    q = 0; y.sample();
    q = 3; y.sample();
    $display("Q %0.2f", y.get_inst_coverage());
  end
endmodule
