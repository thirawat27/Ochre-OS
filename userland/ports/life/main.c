/* Conway's Game of Life: an example of a program in C with a window
 * (libs/system/libc/include/ochre.h).
 *
 * The mouse draws and clears cells. Space stops and starts, S goes one step,
 * R fills the field by chance, C clears it, + and - change the speed.
 *
 * life --steps N ROWS...  prints a field after N steps: rows of '.' and '#'. */
#include <ochre.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

enum { CELL = 10, BAR = 28, MAX_W = 400, MAX_H = 300 };

static unsigned char cells[MAX_H][MAX_W], next[MAX_H][MAX_W];
static int cols = 72, rows = 44;

/* The field has no edges: what leaves it on one side comes back on the other. */
static int neighbours(int x, int y) {
    int n = 0;
    for (int dy = -1; dy <= 1; dy++)
        for (int dx = -1; dx <= 1; dx++)
            if (dx || dy) n += cells[(y + dy + rows) % rows][(x + dx + cols) % cols];
    return n;
}

static void step(void) {
    for (int y = 0; y < rows; y++)
        for (int x = 0; x < cols; x++) {
            int n = neighbours(x, y);
            next[y][x] = n == 3 || (n == 2 && cells[y][x]);
        }
    memcpy(cells, next, sizeof cells);
}

static int print_steps(int argc, char **argv) {
    int steps = argc > 2 ? atoi(argv[2]) : 0;
    cols = argc > 3 ? (int)strlen(argv[3]) : 0;
    rows = argc - 3;
    if (steps < 0 || steps > 100000 || cols < 1 || cols > MAX_W || rows < 1 || rows > MAX_H) {
        fprintf(stderr, "usage: life --steps N ROWS...   (rows of . and #, all as long as the first)\n");
        return 2;
    }
    for (int y = 0; y < rows; y++) {
        if (strlen(argv[3 + y]) != (size_t)cols || strspn(argv[3 + y], ".#") != (size_t)cols) {
            fprintf(stderr, "life: row %d is not %d times . or #\n", y + 1, cols);
            return 2;
        }
        for (int x = 0; x < cols; x++) cells[y][x] = argv[3 + y][x] == '#';
    }
    while (steps--) step();
    for (int y = 0; y < rows; y++) {
        for (int x = 0; x < cols; x++) putchar(cells[y][x] ? '#' : '.');
        putchar('\n');
    }
    return 0;
}

static void fill_by_chance(void) {
    for (int y = 0; y < MAX_H; y++)
        for (int x = 0; x < MAX_W; x++) cells[y][x] = rand() % 4 == 0;
}

/* The picture: the cells, and a line of text below them. */
static void show(ochre_window *window, int running, int speed, long steps) {
    int w = ochre_window_width(window), h = ochre_window_height(window);
    uint32_t *px = malloc((size_t)w * h * sizeof *px);
    if (!px) return;
    int alive = 0;
    for (int y = 0; y < rows; y++)
        for (int x = 0; x < cols; x++) alive += cells[y][x];
    for (int y = 0; y < h; y++)
        for (int x = 0; x < w; x++) {
            int cx = x / CELL, cy = y / CELL, inside = y < h - BAR && cx < cols && cy < rows;
            int gap = x % CELL == 0 || y % CELL == 0;
            uint32_t c = inside ? 0x221a14 : 0x120d0a;
            if (inside && !gap) c = cells[cy][cx] ? 0xf0a040 : 0x2c221a;
            px[y * w + x] = c;
        }
    char line[160];
    snprintf(line, sizeof line, "%s · step %ld · %d cells · %d a second · Space, S, R, C, + −", running ? "Running" : "Stopped", steps, alive, speed);
    ochre_text(px, w, h, 10, h - BAR + 6, line, 13, OCHRE_REGULAR, 0xe8d8c8);
    ochre_window_show(window, px, w, h);
    free(px);
}

static long now_ms(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1000L + t.tv_nsec / 1000000;
}

int main(int argc, char **argv) {
    if (argc > 1 && strcmp(argv[1], "--steps") == 0) return print_steps(argc, argv);
    srand((unsigned)time(NULL));
    fill_by_chance();
    ochre_window *window = ochre_window_open("Life", cols * CELL, rows * CELL + BAR, OCHRE_RESIZABLE);
    if (!window) {
        perror("life: no window");
        return 1;
    }
    int running = 1, speed = 10, drawing = -1; /* what the pressed button makes of cells */
    long steps = 0, due = now_ms();
    for (;;) {
        show(window, running, speed, steps);
        long wait = running ? due - now_ms() : -1;
        ochre_event e;
        int got = ochre_event_wait(&e, running ? (wait > 0 ? (int)wait : 0) : -1);
        for (; got; got = ochre_event_wait(&e, 0)) {
            int x = e.x / CELL, y = e.y / CELL, inside = e.x >= 0 && e.y >= 0 && x < cols && y < rows;
            switch (e.type) {
            case OCHRE_CLOSE:
                ochre_window_close(window);
                return 0;
            case OCHRE_RESIZE:
                cols = e.x / CELL < 1 ? 1 : e.x / CELL > MAX_W ? MAX_W : e.x / CELL;
                rows = (e.y - BAR) / CELL < 1 ? 1 : (e.y - BAR) / CELL > MAX_H ? MAX_H : (e.y - BAR) / CELL;
                break;
            case OCHRE_MOUSE_DOWN:
                if (inside) drawing = cells[y][x] = !cells[y][x];
                break;
            case OCHRE_MOUSE_MOVE:
                if (inside && drawing >= 0) cells[y][x] = (unsigned char)drawing;
                break;
            case OCHRE_MOUSE_UP:
                drawing = -1;
                break;
            case OCHRE_KEY_DOWN:
                switch (e.character) {
                case ' ': running = !running; due = now_ms(); break;
                case 's': case 'S': running = 0; step(); steps++; break;
                case 'r': case 'R': fill_by_chance(); steps = 0; break;
                case 'c': case 'C': memset(cells, 0, sizeof cells); steps = 0; break;
                case '+': case '=': speed = speed < 60 ? speed + 5 : 60; break;
                case '-': speed = speed > 5 ? speed - 5 : 1; break;
                }
            }
        }
        if (running && now_ms() >= due) {
            step();
            steps++;
            due = now_ms() + 1000 / speed;
        }
    }
}
