/* Wide characters (C11 7.29, POSIX): a wchar_t is a Unicode character, and
 * multibyte text is UTF-8. */
#ifndef _WCHAR_H
#define _WCHAR_H
#include <_ochre.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
_OCHRE_BEGIN
#ifndef _OCHRE_WINT
#define _OCHRE_WINT
typedef unsigned wint_t;
#endif
#define WEOF 0xffffffffu
typedef struct { unsigned char _bytes[4]; unsigned _len; } mbstate_t;
struct tm;
size_t mbrtowc(wchar_t *restrict out, const char *restrict s, size_t n, mbstate_t *restrict state);
size_t mbrlen(const char *restrict s, size_t n, mbstate_t *restrict state);
int mbsinit(const mbstate_t *state);
size_t wcrtomb(char *restrict out, wchar_t c, mbstate_t *restrict state);
size_t mbsrtowcs(wchar_t *restrict out, const char **restrict src, size_t room, mbstate_t *restrict state);
size_t wcsrtombs(char *restrict out, const wchar_t **restrict src, size_t room, mbstate_t *restrict state);
wint_t btowc(int c);
int wctob(wint_t c);

size_t wcslen(const wchar_t *s);
size_t wcsnlen(const wchar_t *s, size_t max);
wchar_t *wcscpy(wchar_t *restrict d, const wchar_t *restrict s);
wchar_t *wcsncpy(wchar_t *restrict d, const wchar_t *restrict s, size_t n);
wchar_t *wcscat(wchar_t *restrict d, const wchar_t *restrict s);
wchar_t *wcsncat(wchar_t *restrict d, const wchar_t *restrict s, size_t n);
wchar_t *wcsdup(const wchar_t *s);
int wcscmp(const wchar_t *a, const wchar_t *b);
int wcsncmp(const wchar_t *a, const wchar_t *b, size_t n);
int wcscasecmp(const wchar_t *a, const wchar_t *b);
int wcsncasecmp(const wchar_t *a, const wchar_t *b, size_t n);
int wcscoll(const wchar_t *a, const wchar_t *b);
size_t wcsxfrm(wchar_t *restrict d, const wchar_t *restrict s, size_t n);
wchar_t *wcschr(const wchar_t *s, wchar_t c);
wchar_t *wcsrchr(const wchar_t *s, wchar_t c);
wchar_t *wcsstr(const wchar_t *s, const wchar_t *what);
wchar_t *wcspbrk(const wchar_t *s, const wchar_t *set);
size_t wcsspn(const wchar_t *s, const wchar_t *set);
size_t wcscspn(const wchar_t *s, const wchar_t *set);
wchar_t *wcstok(wchar_t *restrict s, const wchar_t *restrict set, wchar_t **restrict rest);
wchar_t *wmemcpy(wchar_t *restrict d, const wchar_t *restrict s, size_t n);
wchar_t *wmemmove(wchar_t *d, const wchar_t *s, size_t n);
wchar_t *wmemset(wchar_t *d, wchar_t c, size_t n);
int wmemcmp(const wchar_t *a, const wchar_t *b, size_t n);
wchar_t *wmemchr(const wchar_t *s, wchar_t c, size_t n);
int wcwidth(wchar_t c);
int wcswidth(const wchar_t *s, size_t n);

long wcstol(const wchar_t *restrict s, wchar_t **restrict end, int base);
long long wcstoll(const wchar_t *restrict s, wchar_t **restrict end, int base);
unsigned long wcstoul(const wchar_t *restrict s, wchar_t **restrict end, int base);
unsigned long long wcstoull(const wchar_t *restrict s, wchar_t **restrict end, int base);
double wcstod(const wchar_t *restrict s, wchar_t **restrict end);
float wcstof(const wchar_t *restrict s, wchar_t **restrict end);
static inline long double wcstold(const wchar_t *restrict s, wchar_t **restrict end) { return wcstod(s, end); }

wint_t fgetwc(FILE *f);
wint_t getwc(FILE *f);
wint_t getwchar(void);
wint_t ungetwc(wint_t c, FILE *f);
wchar_t *fgetws(wchar_t *restrict out, int n, FILE *restrict f);
wint_t fputwc(wchar_t c, FILE *f);
wint_t putwc(wchar_t c, FILE *f);
wint_t putwchar(wchar_t c);
int fputws(const wchar_t *restrict s, FILE *restrict f);
int fwide(FILE *f, int mode);
int wprintf(const wchar_t *restrict fmt, ...);
int fwprintf(FILE *restrict f, const wchar_t *restrict fmt, ...);
int swprintf(wchar_t *restrict out, size_t room, const wchar_t *restrict fmt, ...);
int vwprintf(const wchar_t *restrict fmt, va_list ap);
int vfwprintf(FILE *restrict f, const wchar_t *restrict fmt, va_list ap);
int vswprintf(wchar_t *restrict out, size_t room, const wchar_t *restrict fmt, va_list ap);
int wscanf(const wchar_t *restrict fmt, ...);
int fwscanf(FILE *restrict f, const wchar_t *restrict fmt, ...);
int swscanf(const wchar_t *restrict s, const wchar_t *restrict fmt, ...);
int vwscanf(const wchar_t *restrict fmt, va_list ap);
int vfwscanf(FILE *restrict f, const wchar_t *restrict fmt, va_list ap);
int vswscanf(const wchar_t *restrict s, const wchar_t *restrict fmt, va_list ap);
size_t wcsftime(wchar_t *restrict out, size_t room, const wchar_t *restrict fmt, const struct tm *restrict m);
_OCHRE_END
#endif
