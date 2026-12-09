// `extern` and `extern forkjoin` subroutines of an interface (IEEE 1800-2017 25.7.4):
// a module connected to the interface gives the body (`task port.name`), exported by its
// modport; a call through any connection runs it; `extern forkjoin` runs the bodies of all
// such modules at once and returns when all have.
interface bus;
  extern task put(input int v);
  extern function int get();
  extern forkjoin task ping(input int id);
  modport tgt(export put, export get, export ping);
  modport ini(import put, import get, import ping);
endinterface

module target_a(bus.tgt b);
  int stored;
  string log = "";
  task b.put(input int v);
    #1 stored = v;
  endtask
  function int b.get();
    return stored * 2;
  endfunction
  task b.ping(input int id);
    #3 log = {log, $sformatf("a%0d@%0t ", id, $time)};
  endtask
endmodule

module target_b(bus.tgt b);
  string log = "";
  task b.ping(input int id);
    #1 log = {log, $sformatf("b%0d@%0t ", id, $time)};
  endtask
endmodule

module initiator(bus.ini b);
  int fails = 0;
  initial begin
    b.put(3);
    if ($time != 1 || b.get() != 6) fails++;
    b.ping(7);
    if ($time != 4) fails++;
  end
endmodule

module top;
  bus b();
  target_a t1(b.tgt);
  target_b t2(b);
  initiator i(b.ini);
  initial begin
    #10 b.put(5);
    if (b.get() != 10) i.fails++;
    b.ping(8);
    if (t1.log == "a7@4 a8@14 " && t2.log == "b7@2 b8@12 " && i.fails == 0) $display("PASSED");
    else $display("FAILED: '%s' '%s' %0d", t1.log, t2.log, i.fails);
  end
endmodule
