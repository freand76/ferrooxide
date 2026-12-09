// $typename of class specializations: the class's name with its parameter values
// (IEEE 1800-2017 20.6.1 gives no form; distinct specializations get distinct names)
package p;
  class C #(int W = 8, type T = int);
  endclass
  class D #(parameter signed [7:0] N = -1);
  endclass
  typedef C #(16, bit [3:0]) C16;
  typedef C #(4, C #(2)) CC;
  typedef C #(16) C16i;
endpackage

module top;
  initial begin
    if ($typename(p::C16) == "p::C#(16,bit[3:0])" && $typename(p::CC) == "p::C#(4,p::C#(2,int))"
        && $typename(p::D) == "p::D#(-1)" && $typename(p::C16) != $typename(p::C16i))
      $display("PASSED");
    else
      $display("FAILED %s %s %s", $typename(p::C16), $typename(p::CC), $typename(p::D));
  end
endmodule
