//! Recognize bibliographic works in the bundled D&D Collection Tracker catalog.
//! The match uses filenames and folder names only. Ambiguous works stay unclassified.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct CatalogBook {
    pub title: String,
    pub edition: String,
    #[serde(rename = "type")]
    pub book_type: String,
    year: Option<u16>,
}

type TitleIndex = HashMap<String, Vec<CatalogBook>>;

static TITLES: LazyLock<TitleIndex> = LazyLock::new(|| {
    let books: Vec<CatalogBook> =
        serde_json::from_str(include_str!("dnd-catalog.json")).expect("valid bundled D&D catalog");
    let mut titles = TitleIndex::new();
    for book in books {
        let title = normalize(&book.title);
        let title = if title == "dungeon master guide" { "dungeon masters guide".into() } else { title };
        titles.entry(title).or_default().push(book);
    }
    titles
});

fn normalize(text: &str) -> String {
    let text = text.to_lowercase();
    let mut result = String::new();
    for (i, ch) in text.char_indices() {
        if ch.is_alphanumeric() {
            result.push(ch);
        } else {
            let possessive = ch == '_'
                && result.ends_with(char::is_alphanumeric)
                && text[i + 1..].strip_prefix('s').is_some_and(|rest| !rest.starts_with(char::is_alphanumeric));
            if !possessive && !matches!(ch, '\'' | '’') && !result.ends_with(' ') {
                result.push(' ');
            }
        }
    }
    result.trim().into()
}

// Match longer spellings first so 5.5e is a single clue.
const MARKERS: &[(&[&str], &str)] = &[
    (&["5", "5e"], "5e (2024)"),
    (&["5e", "2024"], "5e (2024)"),
    (&["5e", "2014"], "5e (2014)"),
    (&["3", "5"], "3.5"),
    (&["3", "0"], "3.0"),
    (&["1e"], "AD&D 1e"),
    (&["2e"], "AD&D 2e"),
    (&["4e"], "4e"),
    (&["5e"], "5e"),
    (&["becmi"], "Basic"),
];

fn edition_marker(words: &[&str]) -> Option<(usize, &'static str)> {
    MARKERS.iter().find(|(marker, _)| words.starts_with(marker)).map(|(marker, edition)| (marker.len(), *edition))
}

fn title_parts(name: &str) -> (String, Vec<&'static str>, Option<u16>) {
    let words: Vec<_> = name.split_whitespace().collect();
    let mut title_words = Vec::new();
    let mut editions = Vec::new();
    let year = words.last().and_then(|word| word.parse().ok()).filter(|year| (1974..=2099).contains(year));
    let mut rest = if year.is_some() { &words[..words.len() - 1] } else { &words[..] };
    for prefix in [&["dungeons", "and", "dragons"][..], &["ad", "d"], &["d", "d"], &["dnd"]] {
        if let Some(suffix) = rest.strip_prefix(prefix) {
            rest = suffix;
            break;
        }
    }
    while let Some((&word, tail)) = rest.split_first() {
        if let Some((length, edition)) = edition_marker(rest) {
            editions.push(edition);
            rest = &rest[length..];
        } else {
            title_words.push(word);
            rest = tail;
        }
    }
    if editions.contains(&"5e") || editions.is_empty() {
        match year {
            Some(2014) => editions.push("5e (2014)"),
            Some(2024) => editions.push("5e (2024)"),
            _ => {}
        }
    }
    (title_words.join(" "), editions, year)
}

fn compatible(book: &CatalogBook, clues: &[&str]) -> bool {
    clues.iter().all(|&clue| book.edition == clue || (clue == "5e" && book.edition.starts_with("5e (")))
}

pub fn match_path(path: &str) -> Option<&'static CatalogBook> {
    let mut parts = path.rsplit(['\\', '/']);
    let (stem, extension) = parts.next()?.rsplit_once('.')?;
    if !(extension.eq_ignore_ascii_case("pdf") || extension.eq_ignore_ascii_case("epub")) {
        return None;
    }
    let name = normalize(stem);
    let (title, mut clues, year) = title_parts(&name);
    let title = if title == "dungeon master guide" { "dungeon masters guide" } else { &title };
    let works = TITLES.get(&name).or_else(|| TITLES.get(title))?;
    let mut possible: Vec<_> = works.iter().filter(|book| compatible(book, &clues)).collect();
    if possible.len() > 1 {
        // An explicit filename clue takes precedence over a broad library folder.
        if !clues.iter().any(|&hint| hint != "5e") {
            for folder in parts {
                clues.extend(title_parts(&normalize(folder)).1);
            }
            possible.retain(|book| compatible(book, &clues));
        }
        if possible.len() > 1 && year.is_some() {
            possible.retain(|book| book.year == year);
        }
    }
    match possible.as_slice() {
        [book] => Some(*book),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_catalog_works_without_guessing_ambiguous_titles() {
        for (path, edition) in [
            (r"D:\dnd-5.5e\D&D 5e - Dungeon Master Guide 2024.pdf", "5e (2024)"),
            ("D&D 5e - Monster Manual 2024.pdf", "5e (2024)"),
            ("5.5e/Player_s Handbook.pdf", "5e (2024)"),
            ("dnd-5.5e/Player_s Handbook Races Tieflings.pdf", "4e"),
            ("5e (2014)/Monster Manual.epub", "5e (2014)"),
        ] {
            assert_eq!(match_path(path).map(|book| book.edition.as_str()), Some(edition), "{path}");
        }
        for path in [
            "Monster Manual.pdf",
            "Elden Ring D&D - Player's Handbook.pdf",
            "Grim Hollow (5.5e) - Player's Guide.pdf",
            "Player's Handbook Races Tieflings.png",
            "5e (2014)/5.5e/Monster Manual.pdf",
        ] {
            assert!(match_path(path).is_none(), "{path}");
        }
    }
}
