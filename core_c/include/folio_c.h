#ifndef FOLIO_C_H
#define FOLIO_C_H

/* Folio C ABI. Strings are UTF-8. Every function returns a status and never throws. */

#include <stddef.h>
#include <stdint.h>

#if defined(_WIN32)
#if defined(FOLIO_C_BUILD)
#define FOLIO_API __declspec(dllexport)
#else
#define FOLIO_API __declspec(dllimport)
#endif
#define FOLIO_CALL __cdecl
#else
#define FOLIO_API __attribute__((visibility("default")))
#define FOLIO_CALL
#endif

#ifdef __cplusplus
#define FOLIO_NOEXCEPT noexcept
extern "C" {
#else
#define FOLIO_NOEXCEPT
#endif

/* Status codes never change meaning. */
typedef int32_t folio_status;
enum {
    FOLIO_OK = 0,
    FOLIO_INVALID_ARGUMENT = 1,
    FOLIO_BUFFER_TOO_SMALL = 2,
    FOLIO_INTERNAL_ERROR = 3
};

/* Increases with every incompatible change to this header. */
FOLIO_API folio_status FOLIO_CALL folio_get_abi_version(uint32_t* version) FOLIO_NOEXCEPT;

/* required receives the byte count including the NUL. Pass NULL and zero to query it. */
FOLIO_API folio_status FOLIO_CALL folio_get_version(char* buffer, size_t capacity, size_t* required) FOLIO_NOEXCEPT;

/* The UTF-8 message for the most recent failed call on this thread, or an empty string.
   Valid until the next call on this thread. */
FOLIO_API const char* FOLIO_CALL folio_last_error(void) FOLIO_NOEXCEPT;

#ifdef __cplusplus
}
#endif

#endif
