// Multiclocked sequences (IEEE 1800-2017 16.13.1): after `##1`, the sequence goes on
// at the first tick of the new clock strictly after the match so far, and that clock
// stays for what follows. Attempts start at the ticks of the first clock.
module top;
  reg c0 = 0, c1 = 0;
  reg a = 1, b = 1, d = 1;
  string p1 = "", f1 = "", p2 = "", f2 = "";

  // c0 rises at 5, 15, 25, ...; c1 at 15, 35, 55, ...
  always #5 c0 = ~c0;
  initial begin
    #15 c1 = 1;
    forever begin
      #10 c1 = 0;
      #10 c1 = 1;
    end
  end

  initial begin
    #12 a = 0;
    #10 a = 1;     // 22
    #8 b = 0;      // 30
    #20 b = 1;     // 50
  end

  // @5: b at 15 (pass); @15: a is 0; @25: b at 35 (fail); @35 and @45: b at 55 (not
  // at 35: strictly after), both pass
  assert property (@(posedge c0) a ##1 @(posedge c1) b)
    p1 = {p1, $sformatf("%0t ", $time)};
  else
    f1 = {f1, $sformatf("%0t ", $time)};

  // d on c1 as well: @5: b at 15, d at 35 (pass); @15 fails; @25: b at 35 fails
  assert property (@(posedge c0) a ##1 @(posedge c1) b ##1 d)
    p2 = {p2, $sformatf("%0t ", $time)};
  else
    f2 = {f2, $sformatf("%0t ", $time)};

  initial begin
    #60;
    if (p1 == "15 55 55 " && f1 == "15 35 " && p2 == "35 " && f2 == "15 35 ")
      $display("PASSED");
    else
      $display("FAILED: '%s' '%s' '%s' '%s'", p1, f1, p2, f2);
    $finish;
  end
endmodule
