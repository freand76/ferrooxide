// --timescale gives the time unit and precision of design elements that the source gives
// none, as a `timescale before the first file would; timeunit/timeprecision and a later
// `timescale still decide where present.
// flags: --timescale 1us/1ns
// expected
module t;
  sub s();
  late l();
  initial begin
    $printtimescale;
    #1.5 $display("t at %0t: $time %0d", $realtime, $time);
  end
endmodule
module sub;
  timeunit 1ns; timeprecision 1ps;
  initial begin
    $printtimescale;
    #1500.5 $display("sub at %0t", $realtime);
  end
endmodule
`timescale 10ns/1ns
module late;
  initial begin
    $printtimescale;
    #2 $display("late at %0t", $realtime);
  end
endmodule
