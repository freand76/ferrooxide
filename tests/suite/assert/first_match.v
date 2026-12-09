// first_match (IEEE 1800-2017 16.9.8): of the matches of a sequence from one start, only
// those at the first tick where it matches; its match items run at those only.
module t;
  reg clk = 0, a = 0, b = 0, c = 0;
  reg [3:0] d = 0;
  integer all_m = 0, first_m = 0, rep_m = 0, imp_pass = 0, imp_fail = 0, plain_fail = 0;
  integer seen = 0;
  always #5 clk = ~clk;
  function void note(int x);
    seen = seen * 10 + x;
  endfunction

  // every match of `a ##[1:3] b`, and only the first ones
  cover sequence (@(posedge clk) a ##[1:3] b) all_m++;
  cover sequence (@(posedge clk) first_match(a ##[1:3] b)) first_m++;
  cover sequence (@(posedge clk) first_match(b[*1:3])) rep_m++;

  // c follows the first b after a (not each b)
  assert property (@(posedge clk) first_match(a ##[1:3] b) |=> c) else imp_fail++;
  cover property (@(posedge clk) first_match(a ##[1:3] b) |=> c) imp_pass++;
  assert property (@(posedge clk) a ##[1:3] b |=> c) else plain_fail++;

  // match items of the first match, with a local variable of the attempt
  sequence noted;
    int x;
    first_match((a, x = d) ##[1:3] b, note(x));
  endsequence
  cover property (@(posedge clk) noted);

  // values for tick k (posedge at 10k-5), set before it
  task step(input ia, input ib, input ic, input [3:0] id);
    a = ia; b = ib; c = ic; d = id;
    @(negedge clk);
  endtask
  initial begin
    step(1, 0, 0, 3);  // 1
    step(0, 1, 0, 0);  // 2: first b
    step(0, 1, 1, 0);  // 3: c after the first b
    step(0, 1, 0, 0);  // 4
    step(0, 0, 0, 0);  // 5
    step(1, 0, 0, 5);  // 6
    step(0, 0, 0, 0);  // 7
    step(0, 1, 0, 0);  // 8: first b
    step(0, 0, 0, 0);  // 9: no c
    step(0, 1, 0, 0);  // 10
    step(0, 0, 0, 0);
    step(0, 0, 0, 0);
    if (all_m == 4 && first_m == 2 && rep_m == 5 && imp_pass == 1 && imp_fail == 1 && plain_fail == 2 && seen == 35)
      $display("PASSED");
    else $display("FAILED %0d %0d %0d %0d %0d %0d %0d", all_m, first_m, rep_m, imp_pass, imp_fail, plain_fail, seen);
    $finish;
  end
endmodule
