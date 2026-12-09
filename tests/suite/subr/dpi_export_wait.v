// expected
// args: dpi_export_wait.c
// Exported tasks that consume time, called from imported tasks (IEEE 1800-2017 35.6):
// the foreign code waits while the simulation runs, and two imported tasks can wait at
// the same time.
module top;
  bit clk;
  int mem [16];
  bit [3:0] waddr;
  int wdata;
  bit we;

  always #5 clk = ~clk;
  always @(posedge clk) if (we) mem[waddr] <= wdata;

  export "DPI-C" task sv_cycles;
  export "DPI-C" task sv_write;
  export "DPI-C" task sv_read;
  export "DPI-C" function sv_now;
  import "DPI-C" context task c_test(input int base);
  import "DPI-C" context task c_ticker(input string who, input int n);

  task sv_cycles(input int n);
    repeat (n) @(posedge clk);
  endtask
  task sv_write(input int a, input int d);
    waddr = a;
    wdata = d;
    we = 1;
    @(posedge clk);
    #1 we = 0;
  endtask
  task sv_read(input int a, output int d);
    @(negedge clk);
    d = mem[a];
  endtask
  function int sv_now();
    return $time;
  endfunction

  initial begin
    c_test(4);
    $display("SV after c_test at %0t", $time);
    fork
      c_ticker("a", 2);
      begin
        #3;
        c_ticker("b", 2);
      end
    join
    $display("SV end at %0t", $time);
    $finish;
  end
endmodule
