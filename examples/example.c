/*
 * cargo rustc --release --lib --features ffi --crate-type cdylib
 * cc examples/example.c -Iinclude -Ltarget/release -lrufdb -o example
 * LD_LIBRARY_PATH=target/release ./example      (DYLD_LIBRARY_PATH on macOS)
 */

#include <stdio.h>

#include "rufdb.h"

static int fail(void) {
    fprintf(stderr, "%s\n", rufdb_last_error());
    return 1;
}

int main(void) {
    rufdb_db *db = rufdb_open("example.json", "{\"title\": \"Hello from C\"}");
    if (!db) return fail();

    if (rufdb_patch(db, "{\"tags\": [\"c\", \"json\"]}") != RUFDB_OK) {
        rufdb_close(db);
        return fail();
    }

    char *json = rufdb_get_data(db);
    if (!json) {
        rufdb_close(db);
        return fail();
    }
    puts(json);
    rufdb_free_string(json);

    rufdb_close(db);
    return 0;
}
