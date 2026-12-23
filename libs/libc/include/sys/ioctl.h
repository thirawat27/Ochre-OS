/* Terminal size. Other requests fail with ENOTTY. */
#ifndef _SYS_IOCTL_H
#define _SYS_IOCTL_H
#include <_ochre.h>
_OCHRE_BEGIN
#define TIOCGWINSZ 0x5413
#define TIOCSWINSZ 0x5414
struct winsize { unsigned short ws_row, ws_col, ws_xpixel, ws_ypixel; };
int ioctl(int fd, unsigned long request, ...);
_OCHRE_END
#endif
