// args: dpi_uart_socket.c
// A UART transmitter fed from a TCP socket through DPI-C imports (IEEE 1800-2017 35), and
// a testbench that decodes the serial line back to ASCII. The line goes to uart.vcd.
//
// Without +uart_port the C side connects to itself and sends a known message, which the
// decoder must give back. Interactively: run with +uart_port=5555, then send bytes with
// `nc 127.0.0.1 5555` (the simulation waits for each byte; it ends when nc closes).
`timescale 1ns / 1ns

// 8N1, least significant bit first, idle high
module uart_tx #(parameter int BitNs = 8680) (output logic tx);
  import "DPI-C" function int uart_listen(input int port, input int selftest);
  import "DPI-C" function int uart_recv();

  task automatic send(input logic [7:0] b);
    tx = 1'b0;
    #BitNs;
    for (int i = 0; i < 8; i++) begin
      tx = b[i];
      #BitNs;
    end
    tx = 1'b1;
    #BitNs;
  endtask

  initial begin
    int port = 0, c;
    bit selftest;
    tx = 1'b1;
    selftest = !$value$plusargs("uart_port=%d", port);
    if (!selftest) $display("uart: waiting for a connection on 127.0.0.1:%0d", port);
    if (uart_listen(port, selftest) < 0) $fatal(1, "uart: cannot listen on port %0d", port);
    #(2 * BitNs);
    for (c = uart_recv(); c >= 0; c = uart_recv()) send(c[7:0]);
    #(2 * BitNs);
    -> tb.done;
  end
endmodule

// decodes the line: a start bit's falling edge, then every bit sampled at its middle
module uart_rx_monitor #(parameter int BitNs = 8680) (input logic rx);
  string text = "";
  int framing_errors = 0;

  always @(negedge rx) begin
    logic [7:0] b;
    #(BitNs / 2);
    if (rx !== 1'b0) begin
      framing_errors++;  // a glitch, not a start bit
    end else begin
      for (int i = 0; i < 8; i++) begin
        #BitNs;
        b[i] = rx;
      end
      #BitNs;
      if (rx !== 1'b1) framing_errors++;  // no stop bit
      $write("%c", b);
      text = {text, string'(b)};
    end
  end
endmodule

module tb;
  import "DPI-C" function string uart_selftest_message();
  localparam int BitNs = 8680;  // 115200 baud
  logic line;
  event done;

  uart_tx #(BitNs) u_tx (.tx(line));
  uart_rx_monitor #(BitNs) u_rx (.rx(line));

  initial begin
    $dumpfile("uart.vcd");
    $dumpvars(0, line);
  end

  initial begin
    @done;
    if ($test$plusargs("uart_port")) begin
      $display("uart: %0d characters, %0d framing errors", u_rx.text.len(), u_rx.framing_errors);
    end else if (u_rx.text == uart_selftest_message() && u_rx.framing_errors == 0) begin
      $display("PASSED");
    end else begin
      $display("FAILED: decoded \"%s\", %0d framing errors", u_rx.text, u_rx.framing_errors);
    end
    $finish;
  end
endmodule
