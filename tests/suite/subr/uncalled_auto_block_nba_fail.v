// A variable of a block inside an automatic task is automatic (IEEE 1800-2017 6.21), and
// an automatic variable cannot be in the event control of a nonblocking assignment
// (10.4.2), also in a task that is never called.
// exit: 1
module m;
  reg g;
  task automatic t;
    begin : blk
      reg v;
      g <= @(v) 0;
    end
  endtask
endmodule
