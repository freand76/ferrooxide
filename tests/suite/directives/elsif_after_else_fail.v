// `elsif after `else is an error (IEEE 1800-2017 22.6).
// exit: 1
`ifdef A
`else
`elsif B
`endif
module t; endmodule
