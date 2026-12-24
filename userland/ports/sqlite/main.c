/* sqlite: a command line for SQLite databases.
 *
 *   sqlite [-csv|-line|-table] [-readonly] [FILE [SQL ...]]
 *
 * Without SQL it reads statements and commands (".help") from the terminal or a pipe. */
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef __ochre__
#include <unistd.h>
#else
#include <io.h>
#define isatty _isatty
#define _exit _Exit
#endif

#include "sqlite/sqlite3.h"

enum mode { TABLE, CSV, LINE };

/* A table is measured in parts of this many rows, so that a large one needs little memory. */
#define PART 500
/* Longer texts are cut in a table. */
#define WIDEST 60

static sqlite3 *db;
static enum mode mode = TABLE;
static int failed;
static volatile sig_atomic_t running;

static void *must(void *p) {
    if (!p) {
        fputs("sqlite: out of memory\n", stderr);
        exit(1);
    }
    return p;
}

/* Ctrl+C stops a statement. At the prompt it leaves the program, and gives the lock back. */
static void on_interrupt(int sig) {
    signal(sig, on_interrupt);
    if (running) {
        sqlite3_interrupt(db);
        return;
    }
    sqlite3_close(db);
    _exit(130);
}

static int wrong(const char *what) {
    fflush(stdout);
    fprintf(stderr, "sqlite: %s\n", what);
    if (sqlite3_errcode(db) == SQLITE_BUSY && sqlite3_db_filename(db, "main"))
        fprintf(stderr, "sqlite: if no other program uses the file, remove the folder %s.lock\n", sqlite3_db_filename(db, "main"));
    failed = 1;
    return 1;
}

/* ---- text -------------------------------------------------------------- */

/* The next character of UTF-8 text, and how many columns it takes. */
static const char *next(const char *s, int *columns) {
    const unsigned char *u = (const unsigned char *)s;
    unsigned c = *u++;
    int more = c >= 0xF0 ? 3 : c >= 0xE0 ? 2 : c >= 0xC0 ? 1 : 0;
    if (more)
        c &= 0x3F >> more;
    while (more-- && (*u & 0xC0) == 0x80)
        c = c << 6 | (*u++ & 0x3F);
    /* Marks above and below, first of all the Thai ones. */
    int none = (c >= 0x300 && c < 0x370) || c == 0xE31 || (c >= 0xE34 && c <= 0xE3A) || (c >= 0xE47 && c <= 0xE4E) || (c >= 0x200B && c <= 0x200F);
    int two = (c >= 0x1100 && c < 0x1160) || (c >= 0x2E80 && c < 0xA4D0) || (c >= 0xAC00 && c < 0xD7A4) || (c >= 0xF900 && c < 0xFB00) || (c >= 0xFF00 && c < 0xFF61) || (c >= 0x1F300 && c < 0x1FB00) || (c >= 0x20000 && c < 0x40000);
    *columns = none ? 0 : two ? 2 : 1;
    return (const char *)u;
}

static int width(const char *s) {
    int all = 0, one;
    while (*s && *s != '\n') {
        s = next(s, &one);
        all += one;
    }
    return all;
}

/* One cell: the first line, cut and filled up to `wide` columns. The last one in a row is not filled. */
static void cell(const char *s, int wide, int right, int last) {
    int all = width(s), one, used = 0;
    int cut = all > wide || strchr(s, '\n') != NULL;
    int room = cut ? wide - 1 : wide;
    if (right && !cut)
        printf("%*s", wide - all, "");
    while (*s && *s != '\n') {
        const char *end = next(s, &one);
        if (used + one > room)
            break;
        /* Control characters would confuse the terminal. */
        if ((unsigned char)*s < ' ' || *s == 127)
            putchar(' ');
        else
            fwrite(s, 1, end - s, stdout);
        used += one;
        s = end;
    }
    if (cut) {
        fputs("…", stdout);
        used++;
    }
    if (!last && (!right || cut))
        printf("%*s", wide - used, "");
}

static void csv(const char *s) {
    if (!strpbrk(s, ",\"\r\n") && *s != ' ') {
        fputs(s, stdout);
        return;
    }
    putchar('"');
    for (; *s; s++) {
        if (*s == '"')
            putchar('"');
        putchar(*s);
    }
    putchar('"');
}

/* A value as text: bytes as in SQL, and NULL as a word where it can be seen. */
static char *value(sqlite3_stmt *st, int i) {
    if (sqlite3_column_type(st, i) == SQLITE_BLOB) {
        const unsigned char *b = sqlite3_column_blob(st, i);
        int n = sqlite3_column_bytes(st, i), most = mode == TABLE && n > 64 ? 64 : n;
        char *t = must(malloc(2 * (size_t)most + 4)), *p = t;
        p += sprintf(p, "x'");
        for (int k = 0; k < most; k++)
            p += sprintf(p, "%02x", b[k]);
        strcpy(p, "'");
        return t;
    }
    const char *s = (const char *)sqlite3_column_text(st, i);
    if (!s)
        s = mode == CSV ? "" : "NULL";
    return strcpy(must(malloc(strlen(s) + 1)), s);
}

/* ---- results ----------------------------------------------------------- */

static void rule(const int *wide, int n) {
    for (int i = 0; i < n; i++) {
        fputs(i ? "  " : "", stdout);
        for (int k = 0; k < wide[i]; k++)
            putchar('-');
    }
    putchar('\n');
}

static void table(sqlite3_stmt *st, char **cells, const char *numbers, int rows, int n, int first) {
    int *wide = must(malloc(n * sizeof *wide));
    for (int i = 0; i < n; i++) {
        wide[i] = width(sqlite3_column_name(st, i));
        for (int r = 0; r < rows; r++) {
            int w = width(cells[r * n + i]) + (strchr(cells[r * n + i], '\n') != NULL);
            if (w > wide[i])
                wide[i] = w;
        }
        if (wide[i] > WIDEST)
            wide[i] = WIDEST;
    }
    if (first) {
        for (int i = 0; i < n; i++) {
            fputs(i ? "  " : "", stdout);
            cell(sqlite3_column_name(st, i), wide[i], 0, i + 1 == n);
        }
        putchar('\n');
        rule(wide, n);
    }
    for (int r = 0; r < rows; r++) {
        for (int i = 0; i < n; i++) {
            fputs(i ? "  " : "", stdout);
            cell(cells[r * n + i], wide[i], numbers[r * n + i], i + 1 == n);
        }
        putchar('\n');
    }
    free(wide);
}

/* Runs one prepared statement and shows its rows. */
static int show(sqlite3_stmt *st) {
    int n = sqlite3_column_count(st), rows = 0, first = 1, rc;
    char **cells = NULL, *numbers = NULL;
    if (mode == TABLE && n) {
        cells = must(calloc((size_t)PART * n, sizeof *cells));
        numbers = must(calloc(PART, n));
    }
    while ((rc = sqlite3_step(st)) == SQLITE_ROW) {
        if (mode == TABLE) {
            for (int i = 0; i < n; i++) {
                int type = sqlite3_column_type(st, i);
                numbers[rows * n + i] = type == SQLITE_INTEGER || type == SQLITE_FLOAT;
                cells[rows * n + i] = value(st, i);
            }
            if (++rows == PART) {
                table(st, cells, numbers, rows, n, first);
                while (rows)
                    for (int i = 0, r = --rows; i < n; i++)
                        free(cells[r * n + i]);
                first = 0;
            }
            continue;
        }
        if (first && mode == CSV)
            for (int i = 0; i < n; i++) {
                csv(sqlite3_column_name(st, i));
                putchar(i + 1 < n ? ',' : '\n');
            }
        if (!first && mode == LINE)
            putchar('\n');
        first = 0;
        for (int i = 0; i < n; i++) {
            char *v = value(st, i);
            if (mode == LINE)
                printf("%s = %s\n", sqlite3_column_name(st, i), v);
            else {
                csv(v);
                putchar(i + 1 < n ? ',' : '\n');
            }
            free(v);
        }
    }
    if (rows)
        table(st, cells, numbers, rows, n, first);
    for (int i = 0; i < rows * n; i++)
        free(cells[i]);
    free(cells);
    free(numbers);
    return rc;
}

/* Runs all statements of a text, up to the first that fails. */
static int run(const char *sql) {
    int rc = SQLITE_OK;
    running = 1;
    while (rc == SQLITE_OK && *sql) {
        sqlite3_stmt *st = NULL;
        rc = sqlite3_prepare_v2(db, sql, -1, &st, &sql);
        if (rc == SQLITE_OK && st) {
            show(st);
            rc = sqlite3_finalize(st);
        }
    }
    running = 0;
    if (rc != SQLITE_OK)
        return wrong(sqlite3_errmsg(db));
    fflush(stdout);
    return 0;
}

/* ---- commands ---------------------------------------------------------- */

/* Calls `each` with the columns of every row, as text. */
static int rows(const char *sql, const char *name, void (*each)(sqlite3_stmt *)) {
    sqlite3_stmt *st;
    if (sqlite3_prepare_v2(db, sql, -1, &st, NULL) != SQLITE_OK)
        return wrong(sqlite3_errmsg(db));
    if (sqlite3_bind_parameter_count(st))
        sqlite3_bind_text(st, 1, name, -1, SQLITE_STATIC);
    while (sqlite3_step(st) == SQLITE_ROW)
        each(st);
    return sqlite3_finalize(st) == SQLITE_OK ? 0 : wrong(sqlite3_errmsg(db));
}

static const char *text(sqlite3_stmt *st, int i) {
    const char *s = (const char *)sqlite3_column_text(st, i);
    return s ? s : "NULL";
}

static void one_name(sqlite3_stmt *st) { printf("%s\n", text(st, 0)); }
static void one_statement(sqlite3_stmt *st) { printf("%s;\n", text(st, 0)); }

/* INSERT statements for all rows of a table. Columns that are computed are left out. */
static void one_table(sqlite3_stmt *st) {
    const char *name = text(st, 0);
    sqlite3_stmt *list, *data;
    printf("%s;\n", text(st, 1));
    sqlite3_str *names = sqlite3_str_new(db), *values = sqlite3_str_new(db);
    if (sqlite3_prepare_v2(db, "SELECT name FROM pragma_table_xinfo(?1) WHERE hidden = 0", -1, &list, NULL) != SQLITE_OK) {
        wrong(sqlite3_errmsg(db));
        list = NULL;
    }
    sqlite3_bind_text(list, 1, name, -1, SQLITE_STATIC);
    for (int i = 0; list && sqlite3_step(list) == SQLITE_ROW; i++) {
        sqlite3_str_appendf(names, i ? ",\"%w\"" : "\"%w\"", text(list, 0));
        sqlite3_str_appendf(values, i ? "||','||quote(\"%w\")" : "quote(\"%w\")", text(list, 0));
    }
    sqlite3_finalize(list);
    char *n = must(sqlite3_str_finish(names)), *v = must(sqlite3_str_finish(values));
    char *sql = must(sqlite3_mprintf("SELECT %s FROM \"%w\"", v, name));
    if (sqlite3_prepare_v2(db, sql, -1, &data, NULL) == SQLITE_OK) {
        char *head = must(sqlite3_mprintf("INSERT INTO \"%w\"(%s) VALUES(", name, n));
        while (sqlite3_step(data) == SQLITE_ROW)
            printf("%s%s);\n", head, text(data, 0));
        sqlite3_free(head);
        if (sqlite3_finalize(data) != SQLITE_OK)
            wrong(sqlite3_errmsg(db));
    } else
        wrong(sqlite3_errmsg(db));
    sqlite3_free(sql);
    sqlite3_free(n);
    sqlite3_free(v);
}

static void left_out(sqlite3_stmt *st) { fprintf(stderr, "sqlite: %s is a virtual table and is left out\n", text(st, 0)); }

static int dump(const char *name) {
    /* Virtual tables keep their data in tables of their own, which cannot be written to directly. */
    int bad = rows("SELECT name FROM sqlite_schema WHERE sql LIKE 'CREATE VIRTUAL%' AND ?1 IN ('', name)", name, left_out);
    if (bad)
        return bad;
    puts("PRAGMA foreign_keys=OFF;\nBEGIN TRANSACTION;");
    bad = rows("SELECT s.name, s.sql FROM sqlite_schema s JOIN pragma_table_list l ON l.name = s.name AND l.schema = 'main'"
               " WHERE s.type = 'table' AND l.type = 'table' AND s.name NOT LIKE 'sqlite\\_%' ESCAPE '\\' AND ?1 IN ('', s.name) ORDER BY s.rowid", name, one_table);
    if (!bad)
        bad = rows("SELECT sql FROM sqlite_schema WHERE type <> 'table' AND sql NOT NULL AND ?1 IN ('', tbl_name) ORDER BY rowid", name, one_statement);
    puts(failed ? "ROLLBACK; -- there were errors" : "COMMIT;");
    return bad;
}

static int read_all(FILE *in, int prompt);

static int command(char *line) {
    char *name = strtok(line, " \t\r\n"), *arg = strtok(NULL, "\r\n");
    if (!arg)
        arg = "";
    if (!strcmp(name, ".quit") || !strcmp(name, ".exit"))
        return -1;
    if (!strcmp(name, ".help")) {
        puts(".tables          names of the tables and views\n"
             ".schema [TABLE]  how they were made\n"
             ".dump [TABLE]    everything as SQL\n"
             ".mode MODE       table, csv or line\n"
             ".read FILE       run the statements in a file\n"
             ".quit            leave (also Ctrl+D)\n"
             "Anything else is SQL and ends with a semicolon.");
        return 0;
    }
    if (!strcmp(name, ".tables"))
        return rows("SELECT name FROM pragma_table_list WHERE schema = 'main' AND type <> 'shadow' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY name", NULL, one_name);
    if (!strcmp(name, ".schema"))
        return rows("SELECT sql FROM sqlite_schema WHERE sql NOT NULL AND ?1 IN ('', tbl_name)"
                    " AND name NOT IN (SELECT name FROM pragma_table_list WHERE type = 'shadow') ORDER BY rowid", arg, one_statement);
    if (!strcmp(name, ".dump"))
        return dump(arg);
    if (!strcmp(name, ".mode")) {
        static const char *const names[] = {"table", "csv", "line"};
        for (int i = 0; i < 3; i++)
            if (!strcmp(arg, names[i])) {
                mode = i;
                return 0;
            }
        return wrong("the modes are table, csv and line");
    }
    if (!strcmp(name, ".read")) {
        static int depth;
        FILE *in = depth < 8 ? fopen(arg, "rb") : NULL;
        if (!in)
            return wrong("cannot open the file");
        depth++;
        int r = read_all(in, 0);
        depth--;
        fclose(in);
        return r;
    }
    return wrong("no such command (.help lists them)");
}

/* Adds a line to `*all`. Returns 0 at the end of the input. */
static int add_line(FILE *in, char **all, size_t *used, size_t *size) {
    size_t from = *used;
    for (int c; (c = fgetc(in)) != EOF;) {
        if (*used + 2 > *size)
            *all = must(realloc(*all, *size = *size ? 2 * *size : 256));
        (*all)[(*used)++] = c ? c : ' ';
        (*all)[*used] = 0;
        if (c == '\n')
            break;
    }
    return *used > from;
}

/* Statements and commands. From a file, the first mistake ends it. */
static int read_all(FILE *in, int prompt) {
    char *all = NULL;
    size_t used = 0, size = 0;
    int r = 0;
    for (;;) {
        if (prompt) {
            fputs(used ? "   ...> " : "sqlite> ", stdout);
            fflush(stdout);
        }
        size_t from = used;
        if (!add_line(in, &all, &used, &size))
            break;
        int is_command = from == 0 && all[0] == '.';
        if (from == 0 && all[strspn(all, " \t\r\n")] == 0) {
            used = 0;
            continue;
        }
        if (!is_command && !sqlite3_complete(all))
            continue;
        r = is_command ? command(all) : run(all);
        used = 0;
        if (r < 0 || (r && !prompt))
            break;
    }
    /* The last statement may have no semicolon. */
    if (used && r == 0)
        r = run(all);
    if (prompt && r >= 0)
        putchar('\n');
    free(all);
    return r;
}

int main(int argc, char **argv) {
    int flags = SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE, i = 1;
    for (; i < argc && argv[i][0] == '-'; i++) {
        const char *o = argv[i] + (argv[i][1] == '-');
        if (!strcmp(o, "-csv"))
            mode = CSV;
        else if (!strcmp(o, "-line"))
            mode = LINE;
        else if (!strcmp(o, "-table"))
            mode = TABLE;
        else if (!strcmp(o, "-readonly"))
            flags = SQLITE_OPEN_READONLY;
        else if (!strcmp(o, "-version")) {
            printf("sqlite %s\n", sqlite3_libversion());
            return 0;
        } else {
            int help = !strcmp(o, "-help");
            fputs("usage: sqlite [-csv|-line|-table] [-readonly] [FILE [SQL ...]]\n", help ? stdout : stderr);
            return help ? 0 : 2;
        }
    }
    const char *file = i < argc ? argv[i++] : ":memory:";
    if (sqlite3_open_v2(file, &db, flags, NULL) != SQLITE_OK) {
        fprintf(stderr, "sqlite: %s: %s\n", file, sqlite3_errmsg(db));
        return 1;
    }
    sqlite3_busy_timeout(db, 3000);
    signal(SIGINT, on_interrupt);
    if (i < argc) {
        for (; i < argc && !failed; i++)
            argv[i][0] == '.' ? command(argv[i]) : run(argv[i]);
    } else {
        int prompt = isatty(0) && isatty(1);
        if (prompt)
            printf("SQLite %s, %s. \".help\" lists the commands.\n", sqlite3_libversion(), file);
        read_all(stdin, prompt);
        /* At a terminal every mistake was seen already. */
        if (prompt)
            failed = 0;
    }
    if (fflush(stdout) || ferror(stdout))
        failed = 1;
    sqlite3_close(db);
    return failed;
}
