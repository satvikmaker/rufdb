/*
 * rufdb: a small JSON database in a file. https://github.com/satvikmaker/rufdb
 *
 * Text in and out is NUL-terminated UTF-8. Functions that return int32_t return
 * RUFDB_OK or one of the errors below; those that return a pointer return NULL
 * on failure. Either way rufdb_last_error() says what went wrong.
 *
 * Use a rufdb_db from one thread at a time.
 */
#ifndef RUFDB_H
#define RUFDB_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

enum {
    RUFDB_OK = 0,
    RUFDB_NULL_ARGUMENT = -1,
    RUFDB_INVALID_UTF8 = -2,
    RUFDB_INVALID_JSON = -3, /* or nested deeper than 127 levels */
    RUFDB_IO = -4
};

typedef struct rufdb_db rufdb_db;

/* Load the JSON file at path, or start from default_json if there is none. The
 * file is created by the first write. Close the result with rufdb_close(). */
rufdb_db *rufdb_open(const char *path, const char *default_json);

/* Release a database. Changes that were not written are lost. */
void rufdb_close(rufdb_db *db);

/* Load the file again, dropping changes that were not written. If there is no
 * file yet, the data stays as it is. */
int32_t rufdb_read(rufdb_db *db);

/* Replace the file with the data, atomically. */
int32_t rufdb_write(const rufdb_db *db);

/* The data as JSON. Release the result with rufdb_free_string(), and do not
 * change its length before you do. */
char *rufdb_get_data(const rufdb_db *db);
void rufdb_free_string(char *string);

/* Replace the data in memory. Call rufdb_write() to store it. */
int32_t rufdb_set_data(rufdb_db *db, const char *json);

/* Apply a JSON Merge Patch (RFC 7396) to the file as one transaction: load it,
 * patch it, write it. Safe to call from several processes at once. On failure
 * neither the file nor the data in memory changes. */
int32_t rufdb_patch(rufdb_db *db, const char *patch_json);

/* Why the last call on this thread failed, or NULL if it succeeded. Calls that
 * cannot fail, rufdb_close() and rufdb_free_string(), do not count. Valid until
 * the next call on this thread that counts. Do not free it. */
const char *rufdb_last_error(void);

#ifdef __cplusplus
}
#endif

#endif
