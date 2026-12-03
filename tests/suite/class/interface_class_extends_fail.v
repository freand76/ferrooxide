// exit: 1
// a class implements an interface class; it cannot extend one (IEEE 1800-2017 8.26)
interface class A; endclass
class K extends A; endclass
module top;
endmodule
