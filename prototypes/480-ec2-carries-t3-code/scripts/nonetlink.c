// PROTOTYPE #480: preloaded into Chromium so that it cannot watch the machine's interfaces. Other containers
// coming and going here otherwise abort its requests (net::ERR_NETWORK_CHANGED).
#define _GNU_SOURCE
#include <errno.h>
#include <sys/socket.h>
#include <sys/syscall.h>
#include <unistd.h>
int socket(int domain, int type, int protocol) {
  if (domain == AF_NETLINK) { errno = EACCES; return -1; }
  return syscall(SYS_socket, domain, type, protocol);
}
