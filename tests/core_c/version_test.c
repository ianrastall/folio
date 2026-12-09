#include <folio_c.h>

#include <stdio.h>
#include <string.h>

#define CHECK(condition) do { \
    if (!(condition)) { \
        fprintf(stderr, "Line %d: %s (%s)\n", __LINE__, #condition, folio_last_error()); \
        return 1; \
    } \
} while (0)

int main(void)
{
    uint32_t abi_version = 0;
    size_t required = 0;
    char version[64] = "";

    CHECK(folio_get_abi_version(NULL) == FOLIO_INVALID_ARGUMENT);
    CHECK(folio_last_error()[0] != '\0');
    CHECK(folio_get_abi_version(&abi_version) == FOLIO_OK);
    CHECK(abi_version >= 1 && folio_last_error()[0] == '\0');

    CHECK(folio_get_version(NULL, 0, &required) == FOLIO_OK);
    CHECK(required > 1 && required <= sizeof(version));
    CHECK(folio_get_version(version, required - 1, &required) == FOLIO_BUFFER_TOO_SMALL);
    CHECK(version[0] == '\0' && folio_last_error()[0] != '\0');
    CHECK(folio_get_version(version, required, &required) == FOLIO_OK);
    CHECK(strlen(version) + 1 == required && folio_last_error()[0] == '\0');
    return 0;
}
