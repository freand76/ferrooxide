// flags: -Werror
// -Werror changes nothing for a design without warnings; $info is no warning.
module t;
  $info("a message");
  initial $display("PASSED");
endmodule
