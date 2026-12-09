//! `folio-cli`: the Folio core from the command line, for checking books and
//! the PDF engine without the app.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use folio_core::book::SearchOptions;
use folio_core::export::ExportFormat;
use folio_core::{Core, Layout, fixtures};

#[derive(Parser)]
#[command(name = "folio-cli", version, about = "Reads books with the Folio core.")]
struct Cli {
    /// pdfium.dll to use; by default the one beside this program.
    #[arg(long, global = true)]
    pdfium: Option<PathBuf>,
    /// The bundled Tesseract folder (bin\tesseract.exe, tessdata\); by default `tesseract` beside this program.
    #[arg(long, global = true)]
    tesseract: Option<PathBuf>,
    /// Where OCR readings are kept; by default a throwaway folder.
    #[arg(long, global = true)]
    data: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Shows a book's title, authors, format and size.
    Info { book: PathBuf },
    /// Lists a book's table of contents.
    Contents { book: PathBuf },
    /// Draws a page of a paged book (PDF, DjVu, XPS, comic) to a PNG file.
    Render {
        book: PathBuf,
        /// Page number, from 1.
        page: u32,
        out: PathBuf,
        /// Width in pixels; the height follows the page's shape.
        #[arg(long, default_value_t = 1000)]
        width: u32,
    },
    /// Searches every page or section of a book and lists the matches.
    Search {
        book: PathBuf,
        query: String,
        #[arg(long)]
        match_case: bool,
        #[arg(long)]
        whole_word: bool,
    },
    /// Writes one file of a reflowable book (a chapter, stylesheet or image) to stdout or a file.
    Resource {
        book: PathBuf,
        /// The file's path inside the book, as the Contents and spine list it.
        path: String,
        out: Option<PathBuf>,
    },
    /// Writes a book's text as Markdown, plain text or Word, chosen by the output's extension (.md, .txt, .docx).
    Export { book: PathBuf, out: PathBuf },
    /// Reads pages of a paged book by OCR and prints their text (pages from 1; all when none are given).
    Ocr { book: PathBuf, pages: Vec<u32> },
    /// Writes the generated test books into a folder.
    Fixtures { folder: PathBuf },
    /// Lists every file extension Folio reads, one per line, as Setup registers them.
    Formats,
}

fn main() -> ExitCode {
    folio_core::panics::install_hook();
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("folio-cli: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), String> {
    if let Command::Formats = cli.command {
        for format in folio_core::formats::FORMATS {
            for extension in format.extensions {
                println!(".{extension}");
            }
        }
        return Ok(());
    }
    let pdfium = cli.pdfium.or_else(folio_core::default_pdfium_path).ok_or("The program folder is unknown.")?;
    // A throwaway library, so checking books never changes the app's recent list.
    let scratch = std::env::temp_dir().join(format!("folio-cli-{}", std::process::id()));
    let tesseract = cli.tesseract.or_else(folio_core::default_tesseract_path);
    let data = cli.data.clone().unwrap_or_else(|| scratch.clone());
    let core = Core::with_ocr(&data, &pdfium, tesseract.as_deref());
    let outcome = match cli.command {
        Command::Info { book } => info(&core, &book),
        Command::Contents { book } => contents(&core, &book),
        Command::Render { book, page, out, width } => render(&core, &book, page, &out, width),
        Command::Search { book, query, match_case, whole_word } => {
            search(&core, &book, &query, SearchOptions { match_case, whole_word })
        }
        Command::Fixtures { folder } => write_fixtures(&folder),
        Command::Formats => unreachable!("listed before the core starts"),
        Command::Export { book, out } => export(&core, &book, &out),
        Command::Ocr { book, pages } => ocr(&core, &book, &pages),
        Command::Resource { book, path, out } => resource(&core, &book, &path, out.as_deref()),
    };
    let _ = std::fs::remove_dir_all(&scratch);
    outcome
}

fn ocr(core: &Core, book: &Path, pages: &[u32]) -> Result<(), String> {
    let info = core.open_book(book).map_err(|e| e.message)?;
    if !info.ocr_available {
        return Err("This book has no pages to read by OCR, or no OCR engine is available.".into());
    }
    let all: Vec<u32> = (1..=info.pages.len() as u32).collect();
    for &page in if pages.is_empty() { &all } else { pages } {
        let index = page.checked_sub(1).ok_or("Pages are numbered from 1.")?;
        let started = std::time::Instant::now();
        let outcome = core.ocr_page(info.id, index).map_err(|e| e.message)?;
        eprintln!("page {page}: {outcome:?} in {} ms", started.elapsed().as_millis());
    }
    Ok(())
}

fn export(core: &Core, book: &Path, out: &Path) -> Result<(), String> {
    let extension = out.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let format = match extension.as_str() {
        "md" | "markdown" => ExportFormat::Markdown,
        "txt" => ExportFormat::Text,
        "docx" => ExportFormat::Word,
        _ => return Err("Give the output a .md, .txt or .docx extension.".into()),
    };
    let info = core.open_book(book).map_err(|e| e.message)?;
    let started = std::time::Instant::now();
    core.export_book(info.id, format, out).map_err(|e| e.message)?;
    println!("{} ({} ms)", out.display(), started.elapsed().as_millis());
    Ok(())
}

fn info(core: &Core, book: &Path) -> Result<(), String> {
    let info = core.open_book(book).map_err(|e| e.message)?;
    println!("Title:    {}", info.title);
    println!("Authors:  {}", if info.authors.is_empty() { "(none)" } else { &info.authors });
    println!("Format:   {}", info.format.name());
    match info.layout {
        Layout::Paged => println!("Pages:    {}", info.pages.len()),
        Layout::Reflowable => {
            println!("Language: {}", info.language);
            println!(
                "Spine:    {} documents{}",
                info.spine.len(),
                if info.right_to_left { ", right to left" } else { "" }
            );
        }
    }
    println!("Contents: {} entries", info.toc.len());
    Ok(())
}

fn contents(core: &Core, book: &Path) -> Result<(), String> {
    let info = core.open_book(book).map_err(|e| e.message)?;
    for entry in &info.toc {
        let target = match (&entry.target, info.layout) {
            (None, _) => String::new(),
            (Some((page, _)), Layout::Paged) => format!("  (page {})", page + 1),
            (Some((index, fragment)), Layout::Reflowable) => {
                let path = &info.spine[*index as usize].path;
                if fragment.is_empty() { format!("  ({path})") } else { format!("  ({path}#{fragment})") }
            }
        };
        println!("{}{}{}", "  ".repeat(entry.depth as usize), entry.title, target);
    }
    Ok(())
}

fn render(core: &Core, book: &Path, page: u32, out: &Path, width: u32) -> Result<(), String> {
    let info = core.open_book(book).map_err(|e| e.message)?;
    if info.layout != Layout::Paged {
        return Err("Only paged books (PDF, DjVu, XPS, comics) can be rendered.".into());
    }
    let index = page.checked_sub(1).ok_or("Pages are numbered from 1.")?;
    let &(w, h) = info.pages.get(index as usize).ok_or(format!("The book has {} pages.", info.pages.len()))?;
    let height = ((f64::from(width) * f64::from(h) / f64::from(w)).round() as u32).max(1);
    let bitmap = core.render_page(info.id, index, width, height).map_err(|e| e.message)?;
    write_png(out, &bitmap).map_err(|e| format!("{} could not be written: {e}", out.display()))?;
    println!("{} ({} × {})", out.display(), bitmap.width, bitmap.height);
    Ok(())
}

fn search(core: &Core, book: &Path, query: &str, options: SearchOptions) -> Result<(), String> {
    let info = core.open_book(book).map_err(|e| e.message)?;
    if !info.searchable {
        return Err("This book has no text to search.".into());
    }
    let started = std::time::Instant::now();
    let mut total = 0;
    if info.layout == Layout::Reflowable {
        // One line per section: "section <n> <path>: <count>", then the matches.
        for (index, item) in info.spine.iter().enumerate() {
            let hits = core.search_text(info.id, index as u32, query, options).map_err(|e| e.message)?;
            total += hits.len();
            println!("section {} {}: {}", index + 1, item.path, hits.len());
            for hit in hits {
                println!("  {}: {}", hit.ordinal, hit.context);
            }
        }
        println!("{total} matches in {:.1} s", started.elapsed().as_secs_f64());
        return Ok(());
    }
    for page in 0..info.pages.len() as u32 {
        for hit in core.search_page(info.id, page, query, options).map_err(|e| e.message)? {
            total += 1;
            let r = hit.rects.first().copied();
            let at =
                r.map(|r| format!(" at {:.4},{:.4}-{:.4},{:.4}", r.left, r.top, r.right, r.bottom)).unwrap_or_default();
            println!("page {}{at}: {}", page + 1, hit.context);
        }
    }
    println!("{total} matches in {:.1} s", started.elapsed().as_secs_f64());
    Ok(())
}

fn resource(core: &Core, book: &Path, path: &str, out: Option<&Path>) -> Result<(), String> {
    let info = core.open_book(book).map_err(|e| e.message)?;
    if path == "-" {
        for item in &info.spine {
            println!("{}  ({} bytes)", item.path, item.size);
        }
        return Ok(());
    }
    let (media_type, bytes) = core.read_resource(info.id, path).map_err(|e| e.message)?;
    match out {
        Some(out) => {
            std::fs::write(out, &bytes).map_err(|e| e.to_string())?;
            println!("{} ({media_type}, {} bytes)", out.display(), bytes.len());
        }
        None => std::io::stdout().write_all(&bytes).map_err(|e| e.to_string())?,
    }
    Ok(())
}

fn write_fixtures(folder: &Path) -> Result<(), String> {
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let write = |name: &str, result: std::io::Result<()>| {
        result.map_err(|e| format!("{name} could not be written: {e}"))?;
        println!("{}", folder.join(name).display());
        Ok::<(), String>(())
    };
    write("sample.epub", fixtures::write_epub(&folder.join("sample.epub"), fixtures::EpubStyle::Epub3))?;
    write("sample-epub2.epub", fixtures::write_epub(&folder.join("sample-epub2.epub"), fixtures::EpubStyle::Epub2))?;
    write("drm.epub", fixtures::write_epub(&folder.join("drm.epub"), fixtures::EpubStyle::Drm))?;
    write("lcp.epub", fixtures::write_epub(&folder.join("lcp.epub"), fixtures::EpubStyle::Lcp))?;
    write("adept.pdf", fixtures::write_adept_pdf(&folder.join("adept.pdf")))?;
    write("sample.mobi", fixtures::write_mobi(&folder.join("sample.mobi"), false))?;
    write("sample.djvu", fixtures::write_djvu(&folder.join("sample.djvu")))?;
    write("sample.xps", fixtures::write_xps(&folder.join("sample.xps")))?;
    write("sample.docx", fixtures::write_docx(&folder.join("sample.docx")))?;
    write("sample.odt", fixtures::write_odt(&folder.join("sample.odt")))?;
    write("sample.rtf", fixtures::write_rtf(&folder.join("sample.rtf")))?;
    write("sample.pdf", fixtures::write_pdf(&folder.join("sample.pdf")))?;
    write("long.pdf", fixtures::write_long_pdf(&folder.join("long.pdf"), 240))?;
    Ok(())
}

/// A minimal PNG writer (8-bit RGBA) for rendered pages.
fn write_png(path: &Path, bitmap: &folio_core::Bitmap) -> std::io::Result<()> {
    let mut raw = Vec::with_capacity((bitmap.width as usize * 4 + 1) * bitmap.height as usize);
    for row in bitmap.pixels.chunks_exact(bitmap.stride as usize) {
        raw.push(0); // no filter
        for px in row[..bitmap.width as usize * 4].as_chunks::<4>().0 {
            raw.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
    }
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&raw)?;
    let compressed = encoder.finish()?;

    let mut png = Vec::new();
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut header = Vec::new();
    header.extend_from_slice(&bitmap.width.to_be_bytes());
    header.extend_from_slice(&bitmap.height.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &header);
    chunk(&mut png, b"IDAT", &compressed);
    chunk(&mut png, b"IEND", &[]);
    std::fs::write(path, png)
}

fn chunk(png: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    png.extend_from_slice(&(data.len() as u32).to_be_bytes());
    png.extend_from_slice(kind);
    png.extend_from_slice(data);
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in kind.iter().chain(data) {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { 0xEDB8_8320 ^ (crc >> 1) } else { crc >> 1 };
        }
    }
    png.extend_from_slice(&(!crc).to_be_bytes());
}
