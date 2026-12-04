interface bus;
  int n;
  extern forkjoin task count();
  extern task put(input logic [7:0] v);
  modport slave(export count, put);
endinterface
module dev(interface a);
  task a.count(); a.n++; endtask
  task a.put(input logic [7:0] v); endtask
  function int a.peek(); return a.n; endfunction
endmodule
module m;
  logic [3:0] x, y;
  covergroup cg;
    cross x, y {
      function CrossQueueType pick(int k);
        pick.push_back('{k, k});
      endfunction
      bins one = pick(1);
    }
  endgroup
endmodule
