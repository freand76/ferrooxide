/* C side of dpi_uart_socket.v: the bytes a UART sends, read from a TCP socket.
 *
 * uart_listen(port, selftest) listens on 127.0.0.1:port (0: any free port) and accepts one
 * connection; with selftest a thread of its own connects and sends uart_selftest_message().
 * uart_recv() blocks until the next byte arrives: the simulation waits for input, so the
 * waveform does not depend on how fast the bytes come. */
#include <arpa/inet.h>
#include <netinet/in.h>
#include <pthread.h>
#include <stdio.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>

static const char message[] = "Hello, UART!\nBytes from a socket, as waves.\n";
static int conn = -1;
static int bound_port;

const char *uart_selftest_message(void) { return message; }

static void *client(void *arg) {
  (void)arg;
  int fd = socket(AF_INET, SOCK_STREAM, 0);
  struct sockaddr_in a = {0};
  a.sin_family = AF_INET;
  a.sin_port = htons(bound_port);
  a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
  if (fd >= 0 && connect(fd, (struct sockaddr *)&a, sizeof a) == 0) {
    ssize_t off = 0, n = (ssize_t)strlen(message);
    while (off < n) {
      ssize_t w = write(fd, message + off, n - off);
      if (w <= 0) break;
      off += w;
    }
  }
  if (fd >= 0) close(fd);
  return NULL;
}

int uart_listen(int port, int selftest) {
  int fd = socket(AF_INET, SOCK_STREAM, 0);
  if (fd < 0) return -1;
  int one = 1;
  setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, sizeof one);
  struct sockaddr_in a = {0};
  a.sin_family = AF_INET;
  a.sin_port = htons(port);
  a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
  socklen_t len = sizeof a;
  if (bind(fd, (struct sockaddr *)&a, sizeof a) != 0 || listen(fd, 1) != 0 ||
      getsockname(fd, (struct sockaddr *)&a, &len) != 0) {
    close(fd);
    return -1;
  }
  bound_port = ntohs(a.sin_port);
  pthread_t t;
  if (selftest && pthread_create(&t, NULL, client, NULL) == 0) pthread_detach(t);
  conn = accept(fd, NULL, NULL);
  close(fd);
  return conn < 0 ? -1 : bound_port;
}

/* the next byte (0..255), or -1 when the peer has closed the connection */
int uart_recv(void) {
  unsigned char c;
  if (conn < 0) return -1;
  if (read(conn, &c, 1) == 1) return c;
  close(conn);
  conn = -1;
  return -1;
}
