// Unpacked arrays declared in a procedural block (IEEE 1800-2017 6.21, 7.4): initialized
// element by element, assigned and printed as a whole, with array methods; static and
// automatic, also in a loop (a fresh automatic array on each pass).
module t;
  integer errors = 0;
  task check(input integer line, input integer got, input integer want);
    if (got !== want) begin
      $display("FAILED line %0d: got %0d want %0d", line, got, want);
      errors = errors + 1;
    end
  endtask
  initial begin : nb
    int arr[3] = '{1,2,3};
    automatic byte bs[0:2] = '{8'd7, -8'd1, 8'd5};
    automatic int a2[2][2] = '{'{1,2},'{3,4}};
    int b2[3];
    string s;
    check(`__LINE__, arr[0], 1); check(`__LINE__, arr[1], 2); check(`__LINE__, arr[2], 3);
    check(`__LINE__, bs[0], 7); check(`__LINE__, bs[1], -1); check(`__LINE__, bs[2], 5);
    check(`__LINE__, a2[0][1], 2); check(`__LINE__, a2[1][0], 3);
    b2 = '{4,5,6};
    check(`__LINE__, arr.sum(), 6);
    check(`__LINE__, b2.sum() with (item * 2), 30);
    s = $sformatf("%p", b2);
    if (s != "'{4, 5, 6}") begin $display("FAILED: %s", s); errors++; end
    b2 = arr;
    check(`__LINE__, b2[2], 3);
    for (int i = 0; i < 2; i++) begin
      automatic int loc[2] = '{i, i + 1};
      check(`__LINE__, loc[1], i + 1);
      loc[0] = 9;
    end
    if (errors == 0) $display("PASSED");
  end
endmodule
