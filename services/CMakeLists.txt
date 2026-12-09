# Integrations with Windows outside the core: moving files, the Recycle Bin and folder changes.
add_library(services STATIC
    include/folio/file_operations.hpp
    include/folio/folder_watcher.hpp
    src/file_operations.cpp
    src/folder_watcher.cpp
)
target_include_directories(services PUBLIC include)
target_link_libraries(services PUBLIC Qt6::Core PRIVATE shell32 ole32)
titania_set_warnings(services)
