// Local variables of sequences and properties (IEEE 1800-2017 16.10) read after parts of
// variable length and assigned in repeated parts: each thread of an attempt has its own
// values. Match items run in order; `##0` sees what its tick assigned; a subroutine call
// of a match item in a consequent gets the values of its thread (16.11).
module t;
  reg clk = 0, req = 0, ack = 0;
  reg [3:0] id = 0, rid = 0;
  integer resp_pass = 0, resp_fail = 0, count_pass = 0, chain_pass = 0, chain_fail = 0;
  integer seen = 0, t_note = 0, notes = 0;
  always #5 clk = ~clk;
  function void note(int x, int r);
    seen = seen * 100 + x * 10 + r;
    t_note = $time;
    notes++;
  endfunction

  // the response carries the request's id, 1 to 3 ticks later
  property resp;
    logic [3:0] x;
    @(posedge clk) (req, x = id) |-> ##[1:3] (ack && rid == x);
  endproperty
  a_resp: assert property (resp) else resp_fail++;
  c_resp: cover property (resp) resp_pass++;

  // the number of ticks of ack after req, checked by the tick after them
  sequence count_ack;
    int n;
    (req, n = 0) ##1 (ack, n++)[*1:$] ##1 (!ack && rid == n);
  endsequence
  c_count: cover property (@(posedge clk) count_ack) count_pass++;

  // y from the x assigned before it in the same match item list
  sequence chain;
    int x, y;
    (req, x = id, y = x + 1) ##0 (y == id + 1);
  endsequence
  a_chain: assert property (@(posedge clk) req |-> chain) else chain_fail++;
  c_chain: cover property (@(posedge clk) req |-> chain) chain_pass++;

  // a call in the consequent, with the antecedent's local variable
  property noted;
    int x;
    @(posedge clk) (req, x = id) |-> ##[1:3] (ack, note(x, rid));
  endproperty
  a_noted: assert property (noted) else ;

  // values for tick k (posedge at 10k-5), set before it
  task step(input r, input [3:0] i, input a, input [3:0] ri);
    req = r; id = i; ack = a; rid = ri;
    @(negedge clk);
  endtask
  initial begin
    step(1, 5, 0, 0);  // 1
    step(1, 6, 0, 0);  // 2
    step(0, 0, 1, 5);  // 3: id 5 answered
    step(0, 0, 1, 6);  // 4: id 6 answered
    step(1, 7, 0, 0);  // 5: id 7 never answered
    step(0, 0, 0, 0);  // 6
    step(0, 0, 0, 0);  // 7
    step(0, 0, 0, 0);  // 8: id 7 fails
    step(0, 0, 0, 0);  // 9
    step(1, 1, 0, 0);  // 10
    step(0, 0, 1, 0);  // 11
    step(0, 0, 1, 0);  // 12
    step(0, 0, 0, 2);  // 13: two acks counted; id 1 fails
    step(0, 0, 0, 0);
    step(0, 0, 0, 0);
    // notes at tick 3 (the attempts of ticks 1 and 2) and 11 (that of tick 10)
    if (resp_pass == 2 && resp_fail == 2 && count_pass == 1 && chain_pass == 4 && chain_fail == 0
        && seen == 556510 && notes == 3 && t_note == 105)
      $display("PASSED");
    else $display("FAILED %0d %0d %0d %0d %0d %0d %0d %0d", resp_pass, resp_fail, count_pass, chain_pass, chain_fail, seen, notes, t_note);
    $finish;
  end
endmodule
