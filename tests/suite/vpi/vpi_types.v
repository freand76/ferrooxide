// expected
// args: vpi_types.c
// The VPI types of SystemVerilog variables (IEEE 1800-2017 37.17): int, byte,
// shortint, longint, bit, time, logic, a net; iterating the int variables of a scope.
module top;
  int i; byte b; shortint s; longint l; bit [3:0] bt; time t; logic [2:0] g; wire w;
  import "DPI-C" context function void types();
  initial types();
endmodule
