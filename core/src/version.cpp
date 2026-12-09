#include <folio/version.hpp>

#include "version_config.hpp"

std::string_view folio::version() noexcept
{
    return FOLIO_PROJECT_VERSION;
}
