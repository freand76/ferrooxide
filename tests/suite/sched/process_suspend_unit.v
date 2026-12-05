// process::suspend and resume (IEEE 1800-2017 9.7) of processes waiting inside a class
// task: on a module event, and on an event property. A trigger while suspended is missed;
// the next one after the resume wakes them.
module top;
  event e;
  class C;
    event ev;
    int t;
    task wait_module();
      @e t = $time;
    endtask
    task wait_prop();
      @ev t = $time;
    endtask
  endclass
  C a = new, b = new;
  process pa, pb;
  int errors;

  initial begin pa = process::self(); a.wait_module(); end
  initial begin pb = process::self(); b.wait_prop(); end

  initial begin
    #1 pa.suspend();
    pb.suspend();
    #1 ->e;
    ->b.ev;
    #1 pa.resume();
    pb.resume();
    #0;
    if (a.t != 0 || b.t != 0) begin $display("FAIL woken while suspended: %0d %0d", a.t, b.t); errors++; end
    #1 ->e;
    ->b.ev;
    #0;
    if (a.t != 4) begin $display("FAIL module event %0d", a.t); errors++; end
    if (b.t != 4) begin $display("FAIL event property %0d", b.t); errors++; end
    if (errors == 0) $display("PASSED");
  end
endmodule
