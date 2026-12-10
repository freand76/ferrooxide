// expected
// args: dpi_disable.c
// An imported task waiting in an exported task when its process is disabled or killed
// (IEEE 1800-2017 35.9): the exported task returns 1 at once, svIsDisabledState is true,
// and the import must call svAckDisabledState and return 1; one that does not is an error.
module top;
  export "DPI-C" task sv_wait;
  export "DPI-C" function sv_now;
  import "DPI-C" context task c_waiter(input string who);
  import "DPI-C" context task c_rude();

  task sv_wait(input int n);
    #n;
  endtask
  function int sv_now();
    return $time;
  endfunction

  process p;

  initial begin
    // disable fork
    fork
      c_waiter("forked");
    join_none
    #25 disable fork;
    $display("%0t: after disable fork", $time);
    // disable of the named block it runs in
    fork
      begin : blk
        c_waiter("block");
        $display("not reached");
      end
      #15 disable blk;
    join
    $display("%0t: after disable blk", $time);
    // kill through its process handle
    fork
      begin
        p = process::self();
        c_waiter("killed");
      end
    join_none
    #12 p.kill();
    $display("%0t: after kill", $time);
    // an import that does not acknowledge
    fork
      c_rude();
    join_none
    #5 disable fork;
    #1 $display("%0t: done", $time);
  end
endmodule
