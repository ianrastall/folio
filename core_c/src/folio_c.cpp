#include <folio_c.h>

#include <folio/core.hpp>

#include <cstring>

namespace {

constexpr uint32_t abiVersion = 1;
thread_local const char* lastError = "";

folio_status fail(folio_status status, const char* message) noexcept
{
    lastError = message;
    return status;
}

}

folio_status FOLIO_CALL folio_get_abi_version(uint32_t* version) noexcept
{
    lastError = "";
    if (!version) {
        return fail(FOLIO_INVALID_ARGUMENT, "An ABI version output is required.");
    }
    *version = abiVersion;
    return FOLIO_OK;
}

folio_status FOLIO_CALL folio_get_version(char* buffer, size_t capacity, size_t* required) noexcept
{
    lastError = "";
    if (!required || (!buffer && capacity != 0)) {
        return fail(FOLIO_INVALID_ARGUMENT, "Provide a size output and a valid buffer or zero capacity.");
    }

    const auto version = folio::core::version();
    *required = version.size() + 1;
    if (!buffer) {
        return FOLIO_OK;
    }
    if (capacity < *required) {
        return fail(FOLIO_BUFFER_TOO_SMALL, "The version buffer is too small.");
    }

    std::memcpy(buffer, version.data(), version.size());
    buffer[version.size()] = '\0';
    return FOLIO_OK;
}

const char* FOLIO_CALL folio_last_error(void) noexcept
{
    return lastError;
}
