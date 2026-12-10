// expected
// args: dpi_caller_info.c
// svGetCallerInfo (IEEE 1800-2017 35.5.3, H.9.4): the file and line of the call of the
// running context import, also through a task; 0 in a non-context import.
module t;
  import "DPI-C" context function void where();
  import "DPI-C" function void where_plain();
  task automatic in_task();
    where();
  endtask
  initial begin
    where();
    in_task();
    where_plain();
    where();
  end
endmodule
