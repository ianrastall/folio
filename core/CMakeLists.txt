# The Rust core, built by Cargo (cmake/Cargo.cmake), seen from C++ through include/folio/core.h and
# the header-only wrapper include/folio/core.hpp.
add_library(core INTERFACE include/folio/core.h include/folio/core.hpp)
target_include_directories(core INTERFACE include)
target_link_libraries(core INTERFACE folio_bridge)
