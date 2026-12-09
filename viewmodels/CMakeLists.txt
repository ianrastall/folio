add_library(viewmodels STATIC
    include/folio/book_view_model.hpp
    include/folio/chapter_layout.hpp
    include/folio/browse_view_model.hpp
    include/folio/core_host.hpp
    include/folio/folder_index.hpp
    include/folio/item_models.hpp
    include/folio/jupiter_import.hpp
    include/folio/main_view_model.hpp
    include/folio/ocr_reader.hpp
    include/folio/page_layout.hpp
    include/folio/reading_settings.hpp
    include/folio/reflowable_reader.hpp
    include/folio/workers.hpp
    src/book_view_model.cpp
    src/browse_view_model.cpp
    src/chapter_layout.cpp
    src/core_host.cpp
    src/folder_index.cpp
    src/item_models.cpp
    src/jupiter_import.cpp
    src/main_view_model.cpp
    src/ocr_reader.cpp
    src/page_layout.cpp
    src/reading_settings.cpp
    src/reflowable_reader.cpp
)
target_include_directories(viewmodels PUBLIC include)
find_package(litehtml CONFIG REQUIRED)
target_link_libraries(viewmodels PUBLIC Qt6::Core Qt6::Gui core services PRIVATE litehtml shlwapi)
set_target_properties(viewmodels PROPERTIES AUTOMOC ON)
titania_set_warnings(viewmodels)
