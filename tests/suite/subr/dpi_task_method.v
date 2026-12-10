// expected
// args: dpi_task_method.c
// An imported task called in a class method (a shared subroutine) whose foreign code
// calls an exported task that waits (IEEE 1800-2017 35.6): the method waits with it, keeps
// its own variables, and continues after the call.
module t;
  export "DPI-C" task sv_wait;
  import "DPI-C" context task c_steps(input int n, input int times, output int sum);

  task sv_wait(input int n);
    #n;
  endtask

  class worker;
    string name;
    int total;
    function new(string name);
      this.name = name;
    endfunction
    task step(int n, int times);
      int local_mark = 100 * n;
      int s;
      c_steps(n, times, s);
      total += s;
      $display("%0t: %s step(%0d x %0d) sum %0d mark %0d", $time, name, n, times, s, local_mark);
    endtask
    task run();
      step(2, 3);
      step(5, 1);
      $display("%0t: %s total %0d", $time, name, total);
    endtask
  endclass

  initial begin
    worker a = new("a"), b = new("b"), c = new("c");
    fork
      a.run();
      b.step(3, 2);
    join
    $display("%0t: joined", $time);
    // disabled while it waits inside the method
    fork
      c.step(10, 5);
    join_none
    #25 disable fork;
    $display("%0t: c disabled, total %0d", $time, c.total);
  end
endmodule
