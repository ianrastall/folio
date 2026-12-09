titania_add_app(app
    OUTPUT_NAME Folio
    DISPLAY_NAME "Folio"
    ICON resources/app.ico
    SOURCES main.cpp main_window.cpp main_window.hpp
)
target_link_libraries(app PRIVATE viewmodels)
