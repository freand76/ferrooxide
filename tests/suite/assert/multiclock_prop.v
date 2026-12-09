// Multiclocked properties (IEEE 1800-2017 16.13.2-16.13.4): the consequent of `|->`
// starts at the nearest tick of its clock at or after the antecedent's match, that of `|=>`
// at the nearest one strictly after; a clock flows on into what follows and an operand of
// `and` or `if` with a clock of its own starts at the nearest tick of that clock.
module top;
  reg c0 = 0, c1 = 0;
  reg a = 1, b = 1, d = 1;
  string r[1:6];

  // c0 rises at 5, 15, 25, ...; c1 at 15, 35, 55, ...
  always #5 c0 = ~c0;
  initial begin
    #15 c1 = 1;
    forever begin
      #10 c1 = 0;
      #10 c1 = 1;
    end
  end

  // b is 0 from 30 to 50; d from 40 on
  initial begin
    #30 b = 0;
    #10 d = 0;
    #10 b = 1;
  end

  property on_c1;
    @(posedge c1) b;
  endproperty

  // each attempt at a c0 tick checks b at the next c1 tick strictly after it
  assert property (@(posedge c0) a |=> @(posedge c1) b) r[1] = {r[1], $sformatf("p%0t ", $time)};
  else r[1] = {r[1], $sformatf("f%0t ", $time)};
  // at the c1 tick at or after it (15 for the attempt at 15)
  assert property (@(posedge c0) a |-> @(posedge c1) b) r[2] = {r[2], $sformatf("p%0t ", $time)};
  else r[2] = {r[2], $sformatf("f%0t ", $time)};
  // d on c1, the antecedent's last clock
  assert property (@(posedge c0) a ##1 @(posedge c1) 1 |-> d) r[3] = {r[3], $sformatf("p%0t ", $time)};
  else r[3] = {r[3], $sformatf("f%0t ", $time)};
  // d sampled at the c0 tick, b at a c1 tick
  assert property (@(posedge c0) if (d) @(posedge c1) b else a) r[4] = {r[4], $sformatf("p%0t ", $time)};
  else r[4] = {r[4], $sformatf("f%0t ", $time)};
  assert property (@(posedge c0) a and @(posedge c1) b) r[5] = {r[5], $sformatf("p%0t ", $time)};
  else r[5] = {r[5], $sformatf("f%0t ", $time)};
  // a named property with a clock of its own
  assert property (@(posedge c0) a |=> on_c1) r[6] = {r[6], $sformatf("p%0t ", $time)};
  else r[6] = {r[6], $sformatf("f%0t ", $time)};

  initial begin
    #60;
    if (r[1] == "p15 f35 f35 p55 p55 " && r[2] == "p15 p15 f35 f35 p55 p55 " && r[3] == "p15 p35 p35 f55 f55 "
        && r[4] == "p15 p15 f35 f35 p45 p55 " && r[5] == r[2] && r[6] == r[1])
      $display("PASSED");
    else
      foreach (r[i]) $display("FAILED %0d: %s", i, r[i]);
    $finish;
  end
endmodule
