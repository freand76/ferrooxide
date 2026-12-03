// Attribute instances (IEEE 1800-2017 5.12) have no meaning to a simulator; their values
// are constant expressions, also of parameters.
module m;
  parameter P = 3;
  (* keep, weight = P * 2, src = "attributes.v:5" *)
  (* full_case *) reg [3:0] r;
  (* dont_touch = 1 *) wire w = 1'b1;
  initial begin
    (* x = 1 *) r = P;
    #1 if (r == 3 && w) $display("PASSED");
    else $display("FAILED");
  end
endmodule
