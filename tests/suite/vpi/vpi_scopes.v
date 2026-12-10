// expected
// args: vpi_scopes.c
// VPI objects for parameters (IEEE 1800-2017 37.18, vpiParameter: by name, in a package,
// local, real, string, overridden; iterated; not writable), generate blocks and named
// blocks as scopes (vpiGenScope, vpiNamedBegin, vpiInternalScope, vpiModule through
// them, vpiInstance from null: top modules and packages), and part selects (vpiPartSelect: read, written, written with a delay).
package p;
  parameter int K = 42;
endpackage
module sub #(parameter D = 1) ();
  reg q;
endmodule
module top;
  parameter W = 8;
  localparam L = W * 2;
  parameter real R = 1.5;
  parameter S = "str";
  reg [7:0] a = 8'b10110100;
  reg [7:0] m [0:1];
  sub #(.D(5)) u();
  for (genvar i = 0; i < 2; i++) begin : g
    reg r;
    if (i == 1) begin : deep
      reg z;
    end
  end
  import "DPI-C" context function void probe();
  initial begin : main
    reg t;
    m[1] = 8'hc3;
    #1 probe();
    $display("a=%b m1=%b", a, m[1]);
    #2 $display("a=%b", a);
  end
endmodule
