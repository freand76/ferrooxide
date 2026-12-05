// A bound on a random variable that names another one given its value later
// (`start < end` with `end < 100`), and disjunctions of which only one part can hold
// (`(k < n) || (k == 0)` with n = 0): the solver finds the values (IEEE 1800-2017 18.5).
class Base;
  rand int unsigned kind;
  function int num(); return 0; endfunction
  constraint pick { (num() <= 2) || (kind >= 2); (kind < num()) || (kind == 0); }
endclass
class Seq extends Base;
  rand int unsigned start_address;
  rand int unsigned end_address;
  constraint order { start_address < end_address; }
endclass
module t;
  Seq s = new;
  int bad = 0;
  initial begin
    repeat (20) begin
      if (!s.randomize() with { start_address >= 50; end_address < 100; }) bad++;
      if (s.kind != 0 || s.start_address < 50 || s.end_address >= 100 || s.start_address >= s.end_address) bad++;
      if (!s.randomize() with { end_address < 50; }) bad++;
      if (s.end_address >= 50 || s.start_address >= s.end_address) bad++;
    end
    if (bad == 0) $display("PASSED");
    else $display("FAILED: %0d", bad);
  end
endmodule
