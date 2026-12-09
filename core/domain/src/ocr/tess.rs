//! Tesseract, run as the bundled `tesseract.exe` in a process of its own,
//! so a crash or hang in it never reaches Folio. The page goes in on stdin
//! as a PNG; words, boxes and confidences come back as TSV on stdout.

use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::RawWord;
use crate::{Error, ErrorKind, Result};

/// Longest a single Tesseract run may take before it is stopped.
const TIME_LIMIT: Duration = Duration::from_secs(180);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Model {
    /// The fast English model, for whole pages.
    Fast,
    /// The best English model, for re-reading words in dispute.
    Best,
}

/// Where the bundled Tesseract lives: `bin\tesseract.exe` and `tessdata\{fast,best}`.
#[derive(Debug, Clone)]
pub struct Tesseract {
    root: PathBuf,
}

impl Tesseract {
    /// The bundled Tesseract under `root`, when it is there.
    pub fn find(root: &Path) -> Option<Self> {
        // Absolute, since Tesseract runs in its own folder.
        let root = std::path::absolute(root).ok()?;
        root.join("bin").join("tesseract.exe").is_file().then_some(Self { root })
    }

    /// The words on a page image (PNG), in pixels. `block` reads the image
    /// as one block of lines (page segmentation mode 6) rather than finding
    /// the page's layout (mode 3).
    pub(super) fn recognize(&self, png: &[u8], model: Model, block: bool) -> Result<Vec<RawWord>> {
        let tessdata = self.root.join("tessdata").join(match model {
            Model::Fast => "fast",
            Model::Best => "best",
        });
        let mut child = Command::new(self.root.join("bin").join("tesseract.exe"))
            .args(["stdin", "stdout", "-l", "eng", "--psm", if block { "6" } else { "3" }, "--dpi", "300"])
            .arg("--tessdata-dir")
            .arg(&tessdata)
            // TSV through settings rather than the "tsv" config file, so only the models need be shipped.
            .args(["-c", "tessedit_create_tsv=1", "-c", "tessedit_create_txt=0"])
            .current_dir(self.root.join("bin"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| Error::new(ErrorKind::Engine, format!("Tesseract could not be started: {e}.")))?;
        // Feed stdin on its own thread so a full stdout pipe can never block both sides.
        let mut stdin = child.stdin.take().expect("stdin is piped");
        let input = png.to_vec();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
        let mut stdout = child.stdout.take().expect("stdout is piped");
        let reader = std::thread::spawn(move || {
            let mut out = Vec::new();
            let _ = stdout.read_to_end(&mut out);
            out
        });
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() > TIME_LIMIT => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Error::new(ErrorKind::Engine, "Tesseract took too long and was stopped."));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(15)),
                Err(e) => return Err(Error::new(ErrorKind::Engine, format!("Tesseract failed: {e}."))),
            }
        };
        let _ = writer.join();
        let output = reader.join().unwrap_or_default();
        if !status.success() {
            return Err(Error::new(ErrorKind::Engine, format!("Tesseract failed ({status}).")));
        }
        Ok(parse_tsv(&String::from_utf8_lossy(&output)))
    }
}

/// Words from Tesseract's TSV: level 5 rows, with their block, paragraph and line.
fn parse_tsv(tsv: &str) -> Vec<RawWord> {
    let mut words = Vec::new();
    for row in tsv.lines().skip(1) {
        let fields: Vec<&str> = row.split('\t').collect();
        if fields.len() < 12 || fields[0] != "5" {
            continue;
        }
        let number = |i: usize| fields[i].trim().parse::<f32>().unwrap_or(0.0);
        let text = fields[11..].join("\t");
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let (left, top, width, height) = (number(6), number(7), number(8), number(9));
        words.push(RawWord {
            text: text.to_owned(),
            left,
            top,
            right: left + width,
            bottom: top + height,
            confidence: number(10),
            line: (number(2) as u32, number(3) as u32, number(4) as u32),
        });
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsv_rows_become_words() {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
                   1\t1\t0\t0\t0\t0\t0\t0\t100\t50\t-1\t\n\
                   5\t1\t1\t1\t1\t1\t10\t20\t30\t12\t96.5\tHello\n\
                   5\t1\t1\t1\t1\t2\t45\t20\t30\t12\t88\tworld\n\
                   5\t1\t1\t1\t2\t1\t10\t40\t30\t12\t95\t \n";
        let words = parse_tsv(tsv);
        assert_eq!(words.len(), 2);
        assert_eq!(words[0].text, "Hello");
        assert_eq!((words[0].left, words[0].right, words[0].confidence), (10.0, 40.0, 96.5));
        assert_eq!(words[1].line, (1, 1, 1));
    }
}
