// exit: 1
// packed dimensions after a class type (IEEE 1800-2017 7.4.1)
class D; endclass
class E; typedef D H; endclass
module top;
  E::H [3:0] h;
endmodule
