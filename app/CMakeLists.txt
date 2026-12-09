titania_add_app(app
    OUTPUT_NAME Folio
    DISPLAY_NAME "Folio"
    ICON resources/app.ico
    SOURCES
        main.cpp
        main_window.cpp main_window.hpp
        book_pane.cpp book_pane.hpp
        browse_window.cpp browse_window.hpp
        message_strip.cpp message_strip.hpp
        page_view.cpp page_view.hpp
        reader_pane.hpp
        reflowable_view.cpp reflowable_view.hpp
        shell.cpp shell.hpp
        panes.cpp panes.hpp
        single_instance.cpp single_instance.hpp
)
target_link_libraries(app PRIVATE viewmodels titania::ui_docking Qt6::Network)
