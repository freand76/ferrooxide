// expected
// args: vpi_values.c
// VPI from foreign code running in DPI-C calls (IEEE 1800-2017 clauses 36-38): objects by
// name and index, the instance tree, properties, values read and written in each format,
// force and release, errors; also from an imported task that waits.
module sub(input [3:0] d, output reg [3:0] q);
  always_comb q = d + 1;
endmodule
module top;
  reg [7:0] a = 8'h3c;
  reg signed [5:0] s = -6'sd5;
  reg [7:0] mem [0:3];
  wire [3:0] w = a[3:0];
  reg [71:0] big = {8'h0f, 32'hdeadbeef, 32'h0123zzxx};
  reg [23:0] txt = "ok";
  string str = "a string";
  real r = 2.5;
  integer count = 0;
  sub u(.d(a[3:0]), .q());
  export "DPI-C" task sv_wait;
  import "DPI-C" context function void probe();
  import "DPI-C" context function void poke();
  import "DPI-C" context function void force_w(input int on);
  import "DPI-C" context task watch(input int n);
  task sv_wait(input int n);
    #n;
  endtask
  initial begin
    foreach (mem[k]) mem[k] = 8'h10 + k;
    #1 probe();
    poke();
    #1 $display("a=%h mem1=%h mem3=%b w=%h big=%h r=%g s=%0d txt=%s", a, mem[1], mem[3], w, big, r, s, txt);
    force_w(1);
    #1 $display("forced w=%h", w);
    a = 8'h22;
    #1 $display("still w=%h", w);
    force_w(0);
    #1 $display("released w=%h", w);
    fork
      watch(3);
      repeat (3) #1 count++;
    join
  end
endmodule
