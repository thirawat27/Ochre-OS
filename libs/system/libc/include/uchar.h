/* UTF-16 and UTF-32 characters (C11 7.28); multibyte text is UTF-8. */
#ifndef _UCHAR_H
#define _UCHAR_H
#include <_ochre.h>
#include <stddef.h>
#include <wchar.h>
_OCHRE_BEGIN
#ifndef __cplusplus
typedef __CHAR16_TYPE__ char16_t;
typedef __CHAR32_TYPE__ char32_t;
#endif
#define __STDC_UTF_16__ 1
#define __STDC_UTF_32__ 1
size_t mbrtoc16(char16_t *restrict out, const char *restrict s, size_t n, mbstate_t *restrict state);
size_t c16rtomb(char *restrict out, char16_t c, mbstate_t *restrict state);
size_t mbrtoc32(char32_t *restrict out, const char *restrict s, size_t n, mbstate_t *restrict state);
size_t c32rtomb(char *restrict out, char32_t c, mbstate_t *restrict state);
_OCHRE_END
#endif
