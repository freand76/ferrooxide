// Interface ports of an array of instances (IEEE 1800-2017 23.3.3.5): one interface
// instance connects to every instance, an interface instance array as large element by
// element; and an interface array port connected to a part of an interface array.
interface cfg_if;
  int scale = 3;
endinterface

interface data_if;
  int v;
endinterface

module unit_cell (cfg_if cfg, data_if d);
  initial #1 d.v = d.v * cfg.scale;
endmodule

module group (data_if ds[2]);
  initial #1 ds[0].v = ds[0].v + 100;
endmodule

module test;
  cfg_if c();
  data_if d[4]();
  data_if e[4]();
  unit_cell cells[3:0] (c, d);
  group g (e[2:3]);
  initial begin
    d[0].v = 1; d[1].v = 2; d[2].v = 3; d[3].v = 4;
    e[0].v = 0; e[1].v = 0; e[2].v = 5; e[3].v = 6;
    #2;
    if (d[0].v != 3 || d[1].v != 6 || d[2].v != 9 || d[3].v != 12 || e[2].v != 105 || e[0].v != 0)
      $display("FAILED %0d %0d %0d %0d %0d", d[0].v, d[1].v, d[2].v, d[3].v, e[2].v);
    else
      $display("PASSED");
  end
endmodule
