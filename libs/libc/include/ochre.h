/* Calls particular to Ochre, with no standard equivalent. */
#ifndef _OCHRE_OCHRE_H
#define _OCHRE_OCHRE_H
#include <_ochre.h>
#include <stdint.h>
_OCHRE_BEGIN
/* This program may crash on purpose (a test): the desktop shows no
 * "stopped working" dialog when it does. Returns 0. */
int ochre_expect_crash(void);

/* Windows. A picture is width * height pixels of 0xRRGGBB, row by row, in
 * memory of the program. Functions that fail return NULL or -1 and set errno. */
typedef struct ochre_window ochre_window;
#define OCHRE_RESIZABLE 1 /* for ochre_window_open */
ochre_window *ochre_window_open(const char *title, int width, int height, int flags);
void ochre_window_close(ochre_window *w);
int ochre_window_title(ochre_window *w, const char *title);
/* The size of the picture in it, without the title bar. */
int ochre_window_width(ochre_window *w);
int ochre_window_height(ochre_window *w);
/* Show a picture; one of another size is stretched to the window. */
int ochre_window_show(ochre_window *w, const uint32_t *pixels, int width, int height);

enum {
    OCHRE_KEY_DOWN = 1, OCHRE_KEY_UP, OCHRE_MOUSE_MOVE, OCHRE_MOUSE_DOWN, OCHRE_MOUSE_UP,
    OCHRE_WHEEL,        /* code: steps, more than 0 towards the user */
    OCHRE_CLOSE,        /* the user wants the window closed */
    OCHRE_FOCUS, OCHRE_BLUR,
    OCHRE_RESIZE,       /* x, y: the new size; the program shows a new picture */
    OCHRE_MOUSE_LEAVE = 16,
    OCHRE_HWHEEL = 20
};
enum { OCHRE_LEFT_BUTTON = 1, OCHRE_RIGHT_BUTTON = 2, OCHRE_MIDDLE_BUTTON = 4 };
enum { OCHRE_SHIFT = 1, OCHRE_CTRL = 2, OCHRE_ALT = 4, OCHRE_CAPS = 8, OCHRE_GUI = 16 };
/* Keys are USB HID usage numbers: letters from OCHRE_KEY_A, digits from OCHRE_KEY_1 (0 is the last). */
enum {
    OCHRE_KEY_A = 0x04, OCHRE_KEY_1 = 0x1e, OCHRE_KEY_0 = 0x27, OCHRE_KEY_ENTER, OCHRE_KEY_ESCAPE, OCHRE_KEY_BACKSPACE,
    OCHRE_KEY_TAB, OCHRE_KEY_SPACE, OCHRE_KEY_F1 = 0x3a, OCHRE_KEY_HOME = 0x4a, OCHRE_KEY_PAGEUP, OCHRE_KEY_DELETE,
    OCHRE_KEY_END, OCHRE_KEY_PAGEDOWN, OCHRE_KEY_RIGHT, OCHRE_KEY_LEFT, OCHRE_KEY_DOWN_ARROW, OCHRE_KEY_UP_ARROW,
    OCHRE_KEY_CTRL = 0xe0, OCHRE_KEY_SHIFT, OCHRE_KEY_ALT
};
typedef struct {
    int type;            /* OCHRE_KEY_DOWN and so on */
    ochre_window *window;
    int x, y;            /* the pointer in the picture */
    int code;            /* the key, the button or the steps of a wheel */
    uint32_t character;  /* what a key types (Unicode), or 0 */
    unsigned mods;       /* OCHRE_SHIFT and so on */
} ochre_event;
/* 1 and the next event, or 0 when none came in ms milliseconds (-1: wait for one). */
int ochre_event_wait(ochre_event *e, int ms);

/* A line of UTF-8 text in the fonts of the system, size in pixels. ochre_text
 * draws it into a picture with its top left at x, y. Both return its width. */
enum { OCHRE_REGULAR, OCHRE_BOLD, OCHRE_MONO };
int ochre_text_width(const char *s, float size, int style);
int ochre_text(uint32_t *pixels, int width, int height, int x, int y, const char *s, float size, int style, uint32_t color);

/* A descriptor that plays the samples written to it (int16_t, channels 1 or 2
 * side by side). write waits while enough of them are queued; close ends it. */
int ochre_sound_open(int rate, int channels);
_OCHRE_END
#endif
