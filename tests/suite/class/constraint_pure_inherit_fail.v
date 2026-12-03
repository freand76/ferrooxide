// exit: 1
// a pure constraint of a base's base is left unless a class between overrides it
// (IEEE 1800-2017 18.5.2)
virtual class A; pure constraint c; pure constraint b; endclass
virtual class M extends A; constraint b { 1; } endclass
class K extends M; constraint c { 1; } endclass
class L extends M; endclass
module top;
endmodule
