# Builds the Cargo workspace as part of the CMake build (stack standard §1.1).
#
# Cargo runs on every build (it is incremental), with the pinned MSVC compiler and linker, into
# build/<preset>/cargo. It produces folio_bridge.lib, imported here as `folio_bridge`, and the Rust
# CLI, copied into bin/ as folio-cli.exe.

find_program(CARGO_EXECUTABLE cargo REQUIRED HINTS "$ENV{CARGO_HOME}/bin" "$ENV{USERPROFILE}/.cargo/bin")

file(READ "${PROJECT_SOURCE_DIR}/Cargo.toml" _cargo_manifest)
string(REGEX MATCH "\\[workspace\\.package\\][^[]*\nversion = \"([^\"]+)\"" _ "${_cargo_manifest}")
if(NOT CMAKE_MATCH_1 STREQUAL PROJECT_VERSION)
    message(FATAL_ERROR "Cargo.toml's workspace version (${CMAKE_MATCH_1}) must equal the project version (${PROJECT_VERSION}).")
endif()

set(FOLIO_CARGO_TARGET_DIR "${CMAKE_BINARY_DIR}/cargo")
if(CMAKE_BUILD_TYPE STREQUAL "Debug")
    set(FOLIO_CARGO_PROFILE_FLAG "")
    set(_cargo_profile_dir debug)
else()
    set(FOLIO_CARGO_PROFILE_FLAG "--release")
    set(_cargo_profile_dir release)
endif()

# Cargo and the C and C++ code it compiles (unrar) use the same pinned toolchain as CMake. The
# variables override any machine-wide CARGO_TARGET_DIR.
set(FOLIO_CARGO_ENV
    "CARGO_TARGET_DIR=${FOLIO_CARGO_TARGET_DIR}"
    "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=${CMAKE_LINKER}"
    "CC=${CMAKE_C_COMPILER}"
    "CXX=${CMAKE_CXX_COMPILER}"
)
# Debug C++ uses the debug C runtime (/MDd), and the C++ compiled into the core (unrar) must match it
# or the link fails on _ITERATOR_DEBUG_LEVEL. cc appends CFLAGS and CXXFLAGS after its own -MD, and
# Rust executables (the CLI, cargo test) link the debug runtime in place of msvcrt.lib.
if(CMAKE_BUILD_TYPE STREQUAL "Debug")
    list(APPEND FOLIO_CARGO_ENV
        "CFLAGS=-MDd"
        "CXXFLAGS=-MDd"
        "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS=-Clink-arg=/NODEFAULTLIB:msvcrt.lib -Clink-arg=msvcrtd.lib"
    )
endif()
set(FOLIO_CARGO ${CMAKE_COMMAND} -E env ${FOLIO_CARGO_ENV} ${CARGO_EXECUTABLE})

set(_cargo_out "${FOLIO_CARGO_TARGET_DIR}/${_cargo_profile_dir}")
set(FOLIO_BRIDGE_LIB "${_cargo_out}/folio_bridge.lib")
set(FOLIO_RUST_CLI "${CMAKE_RUNTIME_OUTPUT_DIRECTORY}/folio-cli.exe")

add_custom_target(cargo_build ALL
    COMMAND ${FOLIO_CARGO} build --locked ${FOLIO_CARGO_PROFILE_FLAG} -p folio_bridge -p folio-cli
    COMMAND ${CMAKE_COMMAND} -E make_directory "${CMAKE_RUNTIME_OUTPUT_DIRECTORY}"
    COMMAND ${CMAKE_COMMAND} -E copy_if_different "${_cargo_out}/folio-cli.exe" "${FOLIO_RUST_CLI}"
    BYPRODUCTS "${FOLIO_BRIDGE_LIB}" "${FOLIO_RUST_CLI}"
    WORKING_DIRECTORY "${PROJECT_SOURCE_DIR}"
    COMMENT "Building the Rust core with Cargo"
    USES_TERMINAL
    VERBATIM
)

add_library(folio_bridge STATIC IMPORTED GLOBAL)
set_target_properties(folio_bridge PROPERTIES IMPORTED_LOCATION "${FOLIO_BRIDGE_LIB}")
add_dependencies(folio_bridge cargo_build)
# From `cargo rustc -p folio_bridge --crate-type staticlib -- --print native-static-libs`.
target_link_libraries(folio_bridge INTERFACE
    advapi32 powrprof shell32 legacy_stdio_definitions kernel32 ntdll userenv ws2_32 dbghelp)
# Rust links the release C runtime; Debug C++ targets use the debug one in its place.
target_link_options(folio_bridge INTERFACE "$<$<CONFIG:Debug>:/NODEFAULTLIB:msvcrt.lib>")
