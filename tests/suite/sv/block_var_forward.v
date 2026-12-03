// A variable of a named block can be named (`blk.v`) by processes written before the
// block (IEEE 1800-2017 23.6: names of block variables are part of the hierarchy that
// exists before simulation); the processes still start in source order.
module t;
  integer order = 0;
  integer first = -1;
  always @(sub.i) sub.j = sub.i;
  initial begin
    first = order;
    order = order + 1;
  end
  initial begin : sub
    static integer i = 1;
    static integer j = 0;
    order = order + 1;
    #1 i = 5;
    #1;
    if (j === 5 && first === 0) $display("PASSED");
    else $display("FAILED j=%0d first=%0d", j, first);
  end
endmodule
