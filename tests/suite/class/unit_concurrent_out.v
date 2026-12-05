// two concurrent calls of one automatic method (a shared subroutine, its frame swapped
// per call) each wait inside a method call with an output argument: the result goes to
// the call that made it, whichever ran in between (IEEE 1800-2017 13.3.1).
class item; int v; endclass
class drv;
  mailbox #(item) m = new;
  int got[int];
  virtual task get(output item t); m.get(t); endtask
  task automatic xfer(int k);
    item req;
    #k;
    get(req);
    // (k and req are this call's)
    got[k] = req == null ? -1 : req.v;
  endtask
  task run();
    fork
      xfer(1);
      xfer(2);
    join
  endtask
endclass
module t;
  initial begin
    drv d = new;
    fork d.run(); join_none
    for (int i = 1; i <= 2; i++) begin
      item x = new;
      x.v = 10 * i;
      #5 d.m.put(x);
    end
    #1;
    // (which waiting call takes which item is open: each takes one)
    if (d.got.num() == 2 && d.got[1] + d.got[2] == 30 && d.got[1] > 0 && d.got[2] > 0) $display("PASSED");
    else $display("FAIL %0d %0d", d.got[1], d.got[2]);
  end
endmodule
