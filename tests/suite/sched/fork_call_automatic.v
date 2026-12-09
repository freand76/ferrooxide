// Fork branches of an automatic subroutine keep the variables of their own call
// (IEEE 1800-2017 6.21): calls from one call site in a loop.
module top;
  int sum = 0, fails = 0;
  string log = "";
  task automatic spawn(int x);
    fork begin #1; sum += x; log = {log, $sformatf("a%0d ", x)}; end join_none
  endtask
  task automatic blockvar(int x);
    begin
      int y = x * 10;
      fork begin #2; log = {log, $sformatf("b%0d ", y)}; end join_none
    end
  endtask
  task automatic looped(int x);
    for (int i = 0; i < 2; i++)
      fork begin #3; log = {log, $sformatf("c%0d.%0d ", x, i)}; end join_any
  endtask
  task automatic outer(int x);
    spawn(x + 100);
  endtask
  function automatic int fn(int x);
    fork begin #4; log = {log, $sformatf("d%0d ", x)}; end join_none
    return x;
  endfunction
  // the branch shares the call's variable while the call runs (it sees the later write)
  task automatic share(int x);
    int v = x;
    fork begin #5; log = {log, $sformatf("e%0d ", v)}; end join_none
    v = x + 50;
    #6;
  endtask
  // a static task: one set of variables for every call
  task stat(input int x);
    fork begin #7; log = {log, $sformatf("f%0d ", x)}; end join_none
  endtask
  class C;
    int id;
    task run(int k);
      fork begin #8; log = {log, $sformatf("g%0d.%0d ", id, k)}; end join_none
    endtask
  endclass
  C c;
  int r;
  initial begin
    for (int i = 0; i < 3; i++) spawn(i);
    #10 if (sum != 3) fails++;
    for (int i = 1; i <= 2; i++) blockvar(i);
    #10;
    for (int i = 5; i <= 6; i++) looped(i);
    #10;
    sum = 0;
    for (int i = 0; i < 2; i++) outer(i);
    #10 if (sum != 201) fails++;
    for (int i = 0; i < 2; i++) r = fn(i);
    #10;
    share(1);
    #10;
    for (int i = 0; i < 2; i++) stat(i);
    #10;
    c = new;
    c.id = 3;
    for (int i = 0; i < 2; i++) c.run(i);
    #10;
    $display("%s", log);
    if (log != "a0 a1 a2 b10 b20 c5.0 c5.1 c6.0 c6.1 a100 a101 d0 d1 e51 f1 f1 g3.0 g3.1 ")
      fails++;
    if (fails == 0) $display("PASSED");
  end
endmodule
