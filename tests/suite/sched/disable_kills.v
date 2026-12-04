// Processes stopped by `disable fork` or by disabling their block end as killed
// (IEEE 1800-2017 9.6.2, 9.6.3, 9.7): status() is KILLED and await() returns.
module t;
  process p1, p2, p3;
  integer errors = 0;
  initial begin
    fork
      begin p1 = process::self(); #100; end
    join_none
    #1;
    disable fork;
    if (p1.status() != process::KILLED) begin $display("FAILED: disable fork status %s", p1.status().name()); errors++; end
    fork
      p1.await();
      #50 begin $display("FAILED: await after disable fork did not return"); errors++; end
    join_any
    disable fork;
    fork : blk
      begin p2 = process::self(); #100; end
      begin p3 = process::self(); #100; end
    join_none
    #1;
    fork
      begin p2.await(); p3.await(); end
      #1 disable blk;
      #50 begin $display("FAILED: await after disable of a block did not return"); errors++; end
    join_any
    disable fork;
    if (p2.status() != process::KILLED || p3.status() != process::KILLED) begin
      $display("FAILED: disable status %s %s", p2.status().name(), p3.status().name()); errors++;
    end
    if (errors == 0) $display("PASSED");
  end
endmodule
