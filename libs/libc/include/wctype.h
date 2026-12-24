/* Classes and case of wide characters (C11 7.30), for all of Unicode. */
#ifndef _WCTYPE_H
#define _WCTYPE_H
#include <_ochre.h>
_OCHRE_BEGIN
#ifndef _OCHRE_WINT
#define _OCHRE_WINT
typedef unsigned wint_t;
#endif
#ifndef WEOF
#define WEOF 0xffffffffu
#endif
typedef unsigned long wctype_t;
typedef int wctrans_t;
int iswalnum(wint_t c);
int iswalpha(wint_t c);
int iswblank(wint_t c);
int iswcntrl(wint_t c);
int iswdigit(wint_t c);
int iswgraph(wint_t c);
int iswlower(wint_t c);
int iswprint(wint_t c);
int iswpunct(wint_t c);
int iswspace(wint_t c);
int iswupper(wint_t c);
int iswxdigit(wint_t c);
wctype_t wctype(const char *name);
int iswctype(wint_t c, wctype_t class_);
wint_t towlower(wint_t c);
wint_t towupper(wint_t c);
wctrans_t wctrans(const char *name);
wint_t towctrans(wint_t c, wctrans_t how);
_OCHRE_END
#endif
