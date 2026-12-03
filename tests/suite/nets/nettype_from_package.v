// Nets of user-defined nettypes declared in a package (IEEE 1800-2017 6.6.7, 26.3): named
// through the package and through an import; a real nettype is a real-valued net.
package p;
  nettype logic [7:0] byte_net;
  nettype real real_net;
endpackage

module test;
  import p::real_net;
  p::byte_net b;
  real_net r;
  assign b = 8'h5a;
  assign r = 2.5;
  initial begin
    #1;
    if (b !== 8'h5a || r != 2.5 || $bits(b) != 8)
      $display("FAILED %h %f", b, r);
    else
      $display("PASSED");
  end
endmodule
