// exit: 1
// A net cannot be of a class type (IEEE 1800-2017 6.7.1).
class C;
endclass
module t;
  typedef C T;
  wire T w;
endmodule
