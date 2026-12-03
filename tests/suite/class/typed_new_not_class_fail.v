// exit: 1
// `T::new` needs a class type
class C; endclass
module top;
  typedef int notc;
  C h;
  initial h = notc::new;
endmodule
