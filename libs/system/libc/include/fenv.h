/* The floating-point environment (C11 7.6), for each thread. Arithmetic, rint,
 * nearbyint and lrint follow the rounding; the other functions of math.h are
 * exact to a few units whatever it is. Exceptions only set flags. */
#ifndef _FENV_H
#define _FENV_H
#include <_ochre.h>
_OCHRE_BEGIN
typedef struct { unsigned __control, __status; } fenv_t;
typedef unsigned fexcept_t;
#ifdef __x86_64__
#define FE_INVALID 0x01
#define FE_DIVBYZERO 0x04
#define FE_OVERFLOW 0x08
#define FE_UNDERFLOW 0x10
#define FE_INEXACT 0x20
#define FE_TONEAREST 0
#define FE_DOWNWARD 0x400
#define FE_UPWARD 0x800
#define FE_TOWARDZERO 0xc00
#else
#define FE_INVALID 0x01
#define FE_DIVBYZERO 0x02
#define FE_OVERFLOW 0x04
#define FE_UNDERFLOW 0x08
#define FE_INEXACT 0x10
#define FE_TONEAREST 0
#define FE_UPWARD 0x400000
#define FE_DOWNWARD 0x800000
#define FE_TOWARDZERO 0xc00000
#endif
#define FE_ALL_EXCEPT (FE_INVALID | FE_DIVBYZERO | FE_OVERFLOW | FE_UNDERFLOW | FE_INEXACT)
#define FE_DFL_ENV ((const fenv_t *)-1)
int feclearexcept(int which);
int fegetexceptflag(fexcept_t *out, int which);
int feraiseexcept(int which);
int fesetexceptflag(const fexcept_t *from, int which);
int fetestexcept(int which);
int fegetround(void);
int fesetround(int how);
int fegetenv(fenv_t *out);
int feholdexcept(fenv_t *out);
int fesetenv(const fenv_t *env);
int feupdateenv(const fenv_t *env);
_OCHRE_END
#endif
