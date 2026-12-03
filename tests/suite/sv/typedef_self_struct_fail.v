// exit: 1
// a struct whose member is of the struct's own type
module top;
  typedef T;
  typedef struct packed {
    T x;
  } T;
endmodule
