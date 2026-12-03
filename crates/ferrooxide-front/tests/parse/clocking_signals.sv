module m(input clk, input a, output logic b, output logic c);
  clocking ck1 @(posedge clk);
    default input #10ns output #5ns;
    input a;
    output b;
    output #3ns c;
    input #1step output #2 d = top.x;
    inout e;
  endclocking
  default clocking ck1;
  initial begin
    ##2;
    ck1.b <= ##1 1;
    ck1.c <= 0;
  end
endmodule
