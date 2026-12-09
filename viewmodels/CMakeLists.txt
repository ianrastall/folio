add_library(viewmodels STATIC
    include/folio/book_view_model.hpp
    include/folio/core_host.hpp
    include/folio/item_models.hpp
    include/folio/jupiter_import.hpp
    include/folio/main_view_model.hpp
    include/folio/page_layout.hpp
    include/folio/workers.hpp
    src/book_view_model.cpp
    src/core_host.cpp
    src/item_models.cpp
    src/jupiter_import.cpp
    src/main_view_model.cpp
    src/page_layout.cpp
)
target_include_directories(viewmodels PUBLIC include)
target_link_libraries(viewmodels PUBLIC Qt6::Core Qt6::Gui core)
set_target_properties(viewmodels PROPERTIES AUTOMOC ON)
titania_set_warnings(viewmodels)
