// Static properties (IEEE 1800-2017 8.9): one variable per class, named `x` in its methods
// (before a name of the enclosing scope), `C::x`, `obj.x` and `this.x`; inherited by
// derived classes; a class of the same name in another module has its own.
module other;
  class C;
    static int x = 100;
    static function int get();
      return x;
    endfunction
  endclass
  int r;
  initial begin
    #1 C::x = C::x + 1;
    r = C::get();
  end
endmodule

module t;
  int x = 5;
  class C;
    static int x = 1;
    static int q[$];
    int id;
    function void bump();
      x = x + 1;
      this.x = this.x + 10;
      q.push_back(x);
    endfunction
    static function int twice();
      return 2 * x;
    endfunction
  endclass
  class D extends C;
    function int get();
      return x + C::x;
    endfunction
  endclass
  class R;
    static rand bit [3:0] s;
    constraint k { s == 9; }
  endclass
  class H;
    C c = new;
    function int get();
      return c.x + this.c.q[0];
    endfunction
    function string text();
      return $sformatf("%0d/%0d", c.x, this.c.q[0]);
    endfunction
  endclass

  other o();
  integer errors = 0;
  task check(input integer line, input [63:0] got, input [63:0] want);
    if (got !== want) begin
      $display("FAILED line %0d: got %0d want %0d", line, got, want);
      errors = errors + 1;
    end
  endtask

  initial begin
    C a = new;
    D d = new;
    R r = new;
    a.bump();
    check(`__LINE__, C::x, 12);
    check(`__LINE__, x, 5);
    check(`__LINE__, a.x, 12);
    d.x = 20;
    check(`__LINE__, C::x, 20);
    check(`__LINE__, d.get(), 40);
    check(`__LINE__, C::twice(), 40);
    C::q.push_back(3);
    check(`__LINE__, C::q.size(), 2);
    check(`__LINE__, a.q[1], 3);
    a.q[0] = 7;
    d.x[3:0] = 4'd6;
    check(`__LINE__, C::q[0], 7);
    check(`__LINE__, C::x, 22);
    check(`__LINE__, r.randomize(), 1);
    check(`__LINE__, R::s, 9);
    begin
      H h = new;
      check(`__LINE__, h.get(), 29);
      check(`__LINE__, h.c.x, 22);
      if (h.text() != "22/7") begin
        $display("FAILED line %0d: %s", `__LINE__, h.text());
        errors = errors + 1;
      end
    end
    #2 check(`__LINE__, o.r, 101);
    if (errors == 0) $display("PASSED");
  end
endmodule
