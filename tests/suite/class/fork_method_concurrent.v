// A method that forks, called from two processes at once: each branch keeps the fork
// block's automatic variable of its own loop pass, and shares the call's variables with
// the call while it runs (IEEE 1800-2017 6.21, 9.3.2).
module top;
  string log = "";
  class S;
    task loop(input int n, input int b);
      for (int i = 0; i < n; i++)
        fork
          automatic int j = i;
          begin #(j + 1); log = {log, $sformatf("%0d:%0d.%0d ", $time, b, j)}; end
        join_none
      wait fork;
    endtask
    task share(int x);
      int v = x;
      fork begin #5; log = {log, $sformatf("%0d:v%0d ", $time, v)}; end join_none
      v = x + 50;
      #6;
    endtask
  endclass
  S s1, s2;
  initial begin
    s1 = new;
    s2 = new;
    fork
      s1.loop(3, 1);
      s2.loop(2, 2);
    join
    fork
      s1.share(1);
      begin #1 s2.share(2); end
    join
    $display("%s", log);
    if (log == "1:2.0 1:1.0 2:2.1 2:1.1 3:1.2 8:v51 9:v52 ") $display("PASSED");
  end
endmodule
