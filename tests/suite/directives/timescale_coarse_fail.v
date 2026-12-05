// A `timescale precision coarser than its unit is an error (IEEE 1800-2017 22.7).
// exit: 1
`timescale 1ns/10ns
module t; endmodule
