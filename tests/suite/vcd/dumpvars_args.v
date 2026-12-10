// expected
// $dumpvars with arguments (IEEE 1800-2017 21.7.1.2): a scope one level deep, a scope with
// all levels below it, a variable, and a second call in the same time step adding to the
// first. Strings have no VCD type and are left out. The test reads its own file back (after
// the $date/$version header).
module leaf(input b);
  logic deep;
endmodule
module mid(input a);
  logic s;
  leaf u2(.b(a));
endmodule
module t;
  logic x, y, z;
  string str = "abc";
  integer fd, n;
  reg [8*80:1] text;
  mid u(.a(x));
  mid v(.a(z));
  initial begin
    $dumpfile("o.vcd");
    $dumpvars(1, t.u);
    $dumpvars(0, y, v);
    x = 0; y = 1; z = 0;
    #1 x = 1;
    #1;
    $dumpflush;
    fd = $fopen("o.vcd", "r");
    n = 0;
    while ($fgets(text, fd)) begin
      n = n + 1;
      if (n > 6) $write("%0s", text);
    end
    $finish;
  end
endmodule
