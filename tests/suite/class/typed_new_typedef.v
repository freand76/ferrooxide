// `T::new` of a typedef of a class specialization (IEEE 1800-2017 8.8)
class C #(int N = 1); int v = N; endclass
typedef C#(5) T;
module top;
  initial begin
    T h;
    h = T::new;
    if (h.v == 5) $display("PASSED");
    else $display("FAILED");
  end
endmodule
