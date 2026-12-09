// Checkers (IEEE 1800-2017 17): instances by order, by name and with `.*`; formal
// arguments of sequences and events (also `posedge c` as an actual), defaults
// `$inferred_clock` and `$inferred_disable` from the instance's context; named properties
// and checker variables in the body; a checker instantiating another one; a checker
// declared after its instances.
module top;
  logic clk = 0, rst = 1, req = 0, ack = 0, gnt = 0;
  string log = "";
  always #5 clk = ~clk;
  default clocking @(posedge clk); endclocking
  default disable iff (rst);
  // h1: req |=> ack passes at 35, disabled by rst before 12; h2: gnt at 45, no ack at 55
  handshake h1(req, ack);
  handshake h2(.req(gnt), .ack(ack), .clk(posedge clk));
  counter cnt(.*);
  initial begin
    #12 rst = 0;
    #10 req = 1;      // 22
    #10 req = 0; ack = 1;  // 32
    #10 ack = 0; gnt = 1; // 42
    #10 gnt = 0;      // 52
    #30;
    if (log == "cov@25 cov@45 top.h2.a_ack@55 ") $display("PASSED");
    else $display("FAILED: %s", log);
    $finish;
  end
endmodule

checker handshake(logic req, logic ack, event clk = $inferred_clock, untyped dis = $inferred_disable);
  property p_ack;
    @(clk) disable iff (dis) req |=> ack;
  endproperty
  a_ack: assert property (p_ack) else top.log = {top.log, $sformatf("%m@%0t ", $time)};
  seq_check s(req, clk);
endchecker

checker seq_check(sequence s, event e);
  c_s: cover property (@(e) s) top.log = {top.log, $sformatf("cov@%0t ", $time)};
endchecker

checker counter(logic clk, logic req);
  // (n counts the ticks with req: never above 1)
  int n = 0;
  always_ff @(posedge clk) if (req) n <= n + 1;
  a_n: assert property (@(posedge clk) n <= 1) else top.log = {top.log, $sformatf("n%0d@%0t ", n, $time)};
endchecker
