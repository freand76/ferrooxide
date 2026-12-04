// A packed array of an enum with a one-bit base type (IEEE 1800-2017 7.4.1, 6.19): the
// array is integral and takes any integral value; its elements are of the enum type.
module t;
  typedef enum logic { OFF = 1'b0, ON = 1'b1 } st_t;
  st_t [3:0] v;
  st_t e;
  initial begin
    v = '0;
    v[2] = ON;
    e = v[2];
    if (v === 4'b0100 && e == ON && e.name() == "ON") $display("PASSED");
    else $display("FAILED %b %s", v, e.name());
  end
endmodule
