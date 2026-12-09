# Tesseract OCR for reading scanned pages: the UB Mannheim build and the English models, pinned by
# SHA-256 in Fetch-Tesseract.ps1, unpacked once into build/tesseract (shared by the presets) and
# copied beside the executable as bin/tesseract, where the core looks for it. Unpacking needs
# 7-Zip and GNU strip (MSYS2); FOLIO_7ZIP and FOLIO_STRIP name them if they are not found.
set(FOLIO_TESSERACT_DIR "${PROJECT_SOURCE_DIR}/build/tesseract")
set(_fetch_args -NoProfile -ExecutionPolicy Bypass -File "${CMAKE_CURRENT_LIST_DIR}/Fetch-Tesseract.ps1"
    -Target "${FOLIO_TESSERACT_DIR}" -Downloads "${PROJECT_SOURCE_DIR}/build/downloads")
if(DEFINED ENV{FOLIO_7ZIP})
    list(APPEND _fetch_args -SevenZip "$ENV{FOLIO_7ZIP}")
endif()
if(DEFINED ENV{FOLIO_STRIP})
    list(APPEND _fetch_args -Strip "$ENV{FOLIO_STRIP}")
endif()
find_program(FOLIO_PWSH NAMES pwsh powershell REQUIRED)
execute_process(COMMAND "${FOLIO_PWSH}" ${_fetch_args} RESULT_VARIABLE _fetched)
if(NOT _fetched EQUAL 0)
    message(FATAL_ERROR "Tesseract could not be fetched (see above).")
endif()
file(REMOVE_RECURSE "${CMAKE_RUNTIME_OUTPUT_DIRECTORY}/tesseract")
file(COPY "${FOLIO_TESSERACT_DIR}/" DESTINATION "${CMAKE_RUNTIME_OUTPUT_DIRECTORY}/tesseract"
    PATTERN "LICENSE" EXCLUDE PATTERN "VERSION" EXCLUDE)
# Its licence and those of the DLLs it loads are in third_party/licenses/tesseract, for Setup.
