// expected
// args: dpi_export_array.c
// Unpacked array arguments of exported subroutines (IEEE 1800-2017 35.5.6, H.7.5): C
// passes a pointer to a C array of the elements, the left bounds first; inputs come in,
// outputs and inouts go back.
module t;
  export "DPI-C" function sv_sum;
  export "DPI-C" function sv_scale;
  export "DPI-C" function sv_rows;
  export "DPI-C" task sv_tick;
  import "DPI-C" context function int c_run();
  import "DPI-C" context task c_task();

  function int sv_sum(input int a[4]);
    int s = 0;
    foreach (a[i]) s += a[i] * (i + 1);
    return s;
  endfunction

  function void sv_scale(input int k, inout int a[4]);
    foreach (a[i]) a[i] *= k;
  endfunction

  // the elements reversed, the values doubled; an x element's value comes back x
  function automatic void sv_rows(input logic [7:0] m[0:1][2:0], output logic [7:0] r[0:1][2:0]);
    for (int i = 0; i < 2; i++)
      for (int j = 0; j < 3; j++)
        r[1 - i][j] = m[i][2 - j] * 2;
  endfunction

  task sv_tick(inout int a[3]);
    #5;
    foreach (a[i]) a[i] += $time;
  endtask

  initial begin
    if (c_run() == 0) $display("arrays ok");
    c_task();
    $display("%0t: done", $time);
  end
endmodule
