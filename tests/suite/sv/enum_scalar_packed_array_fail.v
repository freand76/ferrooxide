// exit: 1
// An element of a packed array of an enum is of the enum type: an integral value needs a
// cast (IEEE 1800-2017 6.19.3).
module t;
  typedef enum logic { OFF, ON } st_t;
  st_t [3:0] v;
  initial v[1] = 1'b1;
endmodule
