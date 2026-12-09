#ifndef FOLIO_CORE_H
#define FOLIO_CORE_H

/* Folio's internal interface to its Rust core (core/bridge), called in process by the view models
   through core.hpp. Not exported and not versioned: it changes with the code. core_c/folio_c.h is
   the versioned ABI for other programs.

   - Strings are fc_str: UTF-8 pointer and byte length, not NUL-terminated. Inputs must be UTF-8.
   - A result is one allocation owning every string and array it points to, freed by its _free
     function. Pixels are written into the caller's memory.
   - Every function catches panics and returns a status. On failure fc_last_error and
     fc_last_error_drm describe it until the next call on the same thread.
   - A core may be used from several threads at once. Calls work on the calling thread. */

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
#define FC_NOEXCEPT noexcept
extern "C" {
#else
#define FC_NOEXCEPT
#endif

typedef int32_t fc_status;
enum {
    FC_OK = 0,
    FC_INVALID_ARGUMENT = 1,
    FC_NOT_FOUND = 2,
    FC_IO = 3,
    FC_UNSUPPORTED = 4,
    FC_DAMAGED = 5,
    FC_PASSWORD = 6,
    FC_ENGINE = 7,
    FC_INTERNAL = 8,
    FC_DRM = 9
};

enum {
    FC_DRM_NONE = 0,
    FC_DRM_ADOBE = 1,
    FC_DRM_READIUM_LCP = 2,
    FC_DRM_APPLE = 3,
    FC_DRM_KINDLE = 4,
    FC_DRM_OTHER = 5
};

enum { FC_LAYOUT_REFLOWABLE = 0, FC_LAYOUT_PAGED = 1 };

typedef struct fc_str {
    const char* data;
    size_t size;
} fc_str;

fc_str fc_last_error(void) FC_NOEXCEPT;
int32_t fc_last_error_drm(void) FC_NOEXCEPT;

/* The core's version: the CMake project version. */
fc_str fc_version(void) FC_NOEXCEPT;

typedef struct fc_core fc_core;

/* data_dir holds the library and OCR readings. tesseract_dir may be empty. */
fc_status fc_core_create(fc_str data_dir, fc_str pdfium_path, fc_str tesseract_dir, fc_core** out) FC_NOEXCEPT;
void fc_core_destroy(fc_core* core) FC_NOEXCEPT;

typedef struct fc_format {
    fc_str key;
    fc_str name;
    const fc_str* extensions; /* lower case, without the dot */
    size_t extension_count;
    int32_t layout;
} fc_format;

typedef struct fc_format_list {
    const fc_format* formats;
    size_t count;
} fc_format_list;

fc_status fc_formats(fc_format_list** out) FC_NOEXCEPT;
void fc_format_list_free(fc_format_list* list) FC_NOEXCEPT;

typedef struct fc_position {
    uint32_t index;   /* page or spine index */
    double fraction;  /* how far into it, 0 to 1 */
    double progress;  /* how far through the book, 0 to 1 */
    double zoom;      /* paged: 0 fit width, -1 fit page, -2 actual size, otherwise a scale */
} fc_position;

typedef struct fc_page_size {
    float width; /* points, rotation applied */
    float height;
} fc_page_size;

typedef struct fc_spine_item {
    fc_str path;
    uint64_t size;
} fc_spine_item;

typedef struct fc_toc_entry {
    fc_str title;
    uint32_t depth;
    uint8_t has_target;    /* 0 for a heading that only groups the entries below it */
    uint32_t target_index; /* page or spine index */
    fc_str target_anchor;  /* reflowable: element id, or empty */
} fc_toc_entry;

typedef struct fc_book_info {
    uint64_t id;
    fc_str format_key;
    fc_str format_name;
    int32_t layout;
    fc_str path;
    fc_str title;
    fc_str authors;
    fc_str language;
    const fc_page_size* pages;
    size_t page_count;
    const fc_spine_item* spine;
    size_t spine_count;
    const fc_toc_entry* toc;
    size_t toc_count;
    uint8_t has_position;
    fc_position position;
    uint8_t searchable;
    uint8_t right_to_left;
    uint8_t two_pages;
    uint8_t ocr_available;
} fc_book_info;

/* preview non-zero opens the book without recording it in the library. */
fc_status fc_open_book(const fc_core* core, fc_str path, int32_t preview, fc_book_info** out) FC_NOEXCEPT;
void fc_book_info_free(fc_book_info* info) FC_NOEXCEPT;
fc_status fc_close_book(const fc_core* core, uint64_t id) FC_NOEXCEPT;

/* Draws a page into height rows of stride bytes, each starting with width BGRA pixels
   (premultiplied, opaque). Bytes past width * 4 in a row are left alone. */
fc_status fc_render_page(const fc_core* core, uint64_t id, uint32_t page, uint32_t width, uint32_t height,
    uint8_t* pixels, size_t stride) FC_NOEXCEPT;

typedef struct fc_resource {
    fc_str media_type;
    const uint8_t* data;
    size_t size;
} fc_resource;

fc_status fc_read_resource(const fc_core* core, uint64_t id, fc_str path, fc_resource** out) FC_NOEXCEPT;
void fc_resource_free(fc_resource* resource) FC_NOEXCEPT;

fc_status fc_save_position(const fc_core* core, uint64_t id, const fc_position* position) FC_NOEXCEPT;
fc_status fc_save_page_layout(const fc_core* core, uint64_t id, int32_t two_pages, int32_t right_to_left) FC_NOEXCEPT;

typedef struct fc_recent_book {
    fc_str path;
    fc_str title;
    fc_str authors;
    fc_str format_key; /* empty for a format this version does not know */
    fc_str format_name;
    double progress;
    int64_t last_opened; /* Unix seconds */
    uint8_t exists;
} fc_recent_book;

typedef struct fc_recent_list {
    const fc_recent_book* books;
    size_t count;
    fc_str problem; /* a problem with the library file, or empty */
} fc_recent_list;

fc_status fc_recent(const fc_core* core, uint32_t limit, fc_recent_list** out) FC_NOEXCEPT;
void fc_recent_list_free(fc_recent_list* list) FC_NOEXCEPT;
fc_status fc_clear_recent(const fc_core* core) FC_NOEXCEPT;

/* Fractions of the displayed page from its top-left corner. */
typedef struct fc_rect {
    float left;
    float top;
    float right;
    float bottom;
} fc_rect;

typedef struct fc_page_hit {
    const fc_rect* rects; /* one per line the match covers */
    size_t rect_count;
    fc_str context;
} fc_page_hit;

typedef struct fc_page_hits {
    const fc_page_hit* hits;
    size_t count;
} fc_page_hits;

fc_status fc_search_page(const fc_core* core, uint64_t id, uint32_t page, fc_str query, int32_t match_case,
    int32_t whole_word, fc_page_hits** out) FC_NOEXCEPT;
void fc_page_hits_free(fc_page_hits* hits) FC_NOEXCEPT;

typedef struct fc_text_hit {
    uint32_t ordinal; /* which match of the document, from 0 */
    fc_str context;
} fc_text_hit;

typedef struct fc_text_hits {
    const fc_text_hit* hits;
    size_t count;
} fc_text_hits;

/* Reflowable books: the matches in one document of the reading order (spine index). */
fc_status fc_search_text(const fc_core* core, uint64_t id, uint32_t index, fc_str query, int32_t match_case,
    int32_t whole_word, fc_text_hits** out) FC_NOEXCEPT;
void fc_text_hits_free(fc_text_hits* hits) FC_NOEXCEPT;

/* What reading a page by OCR found. */
typedef struct fc_ocr_outcome {
    uint8_t own_text; /* non-zero: the page has text of its own and was not read */
    uint32_t words;
    uint32_t agreed; /* words both engines read the same */
    uint32_t reread; /* words read again at twice the size */
} fc_ocr_outcome;

/* Paged books: reads a page by OCR when it has no text of its own, and keeps the text. Takes
   seconds. FC_ENGINE means no OCR engine can run. */
fc_status fc_ocr_page(const fc_core* core, uint64_t id, uint32_t page, fc_ocr_outcome* out) FC_NOEXCEPT;

#define FC_EXPORT_MARKDOWN 0u
#define FC_EXPORT_TEXT 1u
#define FC_EXPORT_WORD 2u

/* Writes the book's text to path as Markdown, plain text or Word (FC_EXPORT_*). */
fc_status fc_export_book(const fc_core* core, uint64_t id, uint32_t format, fc_str path) FC_NOEXCEPT;

/* Browse */

typedef struct fc_fact {
    fc_str label;
    fc_str value;
} fc_fact;

typedef struct fc_inspection {
    const fc_fact* facts;
    size_t fact_count;
    float native_width; /* source pixels of the whole page for a scan, or 0 */
    float native_height;
    uint8_t has_center; /* non-zero: the page's text area is centred at center_x, center_y (fractions) */
    float center_x;
    float center_y;
} fc_inspection;

/* Facts about a book and one of its pages. sample_only: only what a preview needs. */
fc_status fc_inspect_book(
    const fc_core* core, uint64_t id, uint32_t page, int32_t sample_only, fc_inspection** out) FC_NOEXCEPT;
void fc_inspection_free(fc_inspection* inspection) FC_NOEXCEPT;

/* Paged books: draws the part of a page between left, top, right and bottom (fractions of the page)
   at width by height pixels, as fc_render_page does. */
fc_status fc_render_region(const fc_core* core, uint64_t id, uint32_t page, float left, float top, float right,
    float bottom, uint32_t width, uint32_t height, uint8_t* pixels, size_t stride) FC_NOEXCEPT;

typedef struct fc_sample {
    uint32_t index; /* the reading-order document the text comes from */
    fc_str text;
} fc_sample;

/* Reflowable books: a sample of the text from document from on. */
fc_status fc_sample_text(const fc_core* core, uint64_t id, uint32_t from, fc_sample** out) FC_NOEXCEPT;
void fc_sample_free(fc_sample* sample) FC_NOEXCEPT;

typedef struct fc_catalog_match {
    uint8_t found; /* non-zero: the name identifies a book of the D&D catalog */
    fc_str title; /* static strings */
    fc_str edition;
    fc_str book_type;
} fc_catalog_match;

/* The book of the bundled D&D catalog a file's name and folders identify. Needs no core. */
fc_status fc_match_catalog(fc_str path, fc_catalog_match* out) FC_NOEXCEPT;

typedef struct fc_selection {
    fc_str text;
    const fc_rect* rects;
    size_t rect_count;
} fc_selection;

fc_status fc_select_text(const fc_core* core, uint64_t id, uint32_t page, float from_x, float from_y, float to_x,
    float to_y, int32_t by_word, fc_selection** out) FC_NOEXCEPT;
void fc_selection_free(fc_selection* selection) FC_NOEXCEPT;

#ifdef __cplusplus
}
#endif

#endif
