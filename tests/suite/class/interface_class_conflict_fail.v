// exit: 1
// a parameter two interface classes declare differently needs a declaration of the
// extending interface class's own (IEEE 1800-2017 8.26.6)
interface class A; parameter int W = 1; endclass
interface class B; parameter int W = 2; endclass
interface class C extends A, B; endclass
module top;
endmodule
