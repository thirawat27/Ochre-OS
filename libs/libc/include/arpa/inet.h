#ifndef _ARPA_INET_H
#define _ARPA_INET_H
#include <netinet/in.h>
_OCHRE_BEGIN
int inet_pton(int family, const char *restrict s, void *restrict out);
const char *inet_ntop(int family, const void *restrict addr, char *restrict out, socklen_t room);
in_addr_t inet_addr(const char *s);
char *inet_ntoa(struct in_addr a);
static inline int inet_aton(const char *s, struct in_addr *out) { return inet_pton(AF_INET, s, out) == 1; }
_OCHRE_END
#endif
