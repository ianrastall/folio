# PDFium from pdfium-binaries, pinned by SHA-256 (the release Jupiter Folio and dnd-librarian use).
# The Rust core loads pdfium.dll at run time from beside the executable; nothing links it.
FetchContent_Declare(folio_pdfium
    URL https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8076/pdfium-win-x64.tgz
    URL_HASH SHA256=808d36da9bc5a3104315fb307c80998121f565ee53953633bf33e80d7429e5ac
    DOWNLOAD_EXTRACT_TIMESTAMP FALSE
    DOWNLOAD_DIR "${PROJECT_SOURCE_DIR}/build/downloads"
)
FetchContent_MakeAvailable(folio_pdfium)
file(MAKE_DIRECTORY "${CMAKE_RUNTIME_OUTPUT_DIRECTORY}")
configure_file("${folio_pdfium_SOURCE_DIR}/bin/pdfium.dll" "${CMAKE_RUNTIME_OUTPUT_DIRECTORY}/pdfium.dll" COPYONLY)

# One notice file for setup's licenses folder: PDFium's license and those of the libraries built into it.
set(FOLIO_PDFIUM_NOTICE "${CMAKE_BINARY_DIR}/licenses/pdfium-licenses.txt")
file(READ "${folio_pdfium_SOURCE_DIR}/LICENSE" _pdfium_notice)
string(PREPEND _pdfium_notice "PDFium (pdfium-binaries chromium/8076)\n\n")
file(GLOB _pdfium_licenses "${folio_pdfium_SOURCE_DIR}/licenses/*")
list(SORT _pdfium_licenses)
foreach(_license IN LISTS _pdfium_licenses)
    get_filename_component(_name "${_license}" NAME)
    file(READ "${_license}" _text)
    string(APPEND _pdfium_notice "\n\n==== ${_name} ====\n\n${_text}")
endforeach()
file(WRITE "${FOLIO_PDFIUM_NOTICE}" "${_pdfium_notice}")
