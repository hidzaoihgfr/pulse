//! Tirer le texte d'un document : PDF, Word, texte, et pages scannées.
//!
//! Un fichier peut être abîmé, ou piégé : il est lu par un second Pulse, minuscule et sans fenêtre, qui ne fait que ça.
//! S'il se bloque ou s'arrête, Pulse continue ; et sa mémoire est rendue aussitôt.
use super::sight;
use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{Duration, Instant};

/// Lance ce programme comme lecteur : `pulse.exe --lire <fichier>`.
const FLAG: &str = "--lire";
/// Ce que des bibliothèques écriraient d'elles-mêmes avant la réponse est ignoré.
const MARK: &str = "\u{1}PULSE\u{1}";
pub const MAX_BYTES: u64 = 60_000_000;
/// Une page scannée prend une seconde ou deux : au-delà, la suite est laissée de côté.
const MAX_SCANNED: usize = 40;
const MAX_CHARS: usize = 3_000_000;

/// Formats lus. Les images ne le sont que si on les dépose.
pub const DOCUMENTS: &[&str] = &["pdf", "docx", "txt", "md", "csv"];
pub const IMAGES: &[&str] = &["png", "jpg", "jpeg", "bmp"];

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Text {
    pub pages: Vec<String>,
    /// Pages lues comme des images : une lettre peut manquer.
    pub scanned: bool,
    /// Le document continue au-delà de ce qui a été lu.
    pub cut: bool,
    /// Photo ou capture : réduite, en base64, pour que l'IA la regarde.
    #[serde(default)]
    pub image: Option<String>,
}

impl Text {
    pub fn is_empty(&self) -> bool {
        self.pages.iter().all(|p| p.trim().is_empty())
    }
}

pub fn extension(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

// ---------------- Côté lecteur ----------------

/// Si ce lancement est celui d'un lecteur, il lit, répond et s'arrête. À appeler avant tout le reste.
pub fn serve() -> bool {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if args.len() != 3 || args[1] != FLAG {
        return false;
    }
    std::panic::set_hook(Box::new(|_| {}));
    let r = extract(Path::new(&args[2])).map_err(|e| e.to_string());
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = write!(out, "{MARK}{}", serde_json::to_string(&r).unwrap_or_default());
    let _ = out.flush();
    true
}

fn extract(path: &Path) -> AppResult<Text> {
    let bytes = std::fs::read(path)?;
    let mut t = match extension(path).as_str() {
        "pdf" => pdf(&bytes)?,
        "docx" => Text { pages: word(&bytes)?, ..Default::default() },
        "txt" | "md" | "csv" => Text { pages: vec![plain(&bytes)], ..Default::default() },
        e if IMAGES.contains(&e) => {
            use base64::Engine;
            let i = sight::open_image(&bytes)?;
            Text { pages: vec![sight::read_image(&i).unwrap_or_default().join("\n")], scanned: true, cut: false, image: Some(base64::engine::general_purpose::STANDARD.encode(i.small_png()?)) }
        }
        _ => return Err(AppError::msg("Je ne sais pas lire ce type de fichier.")),
    };
    let mut left = MAX_CHARS;
    for p in &mut t.pages {
        *p = tidy(p);
        if p.len() > left {
            let end = (0..=left).rev().find(|i| p.is_char_boundary(*i)).unwrap_or(0);
            p.truncate(end);
            t.cut = true;
        }
        left -= p.len();
    }
    Ok(t)
}

/// Une page sans vraies phrases est sans doute une image.
fn is_bare(page: &str) -> bool {
    page.chars().filter(|c| c.is_alphanumeric()).count() < 15
}

fn pdf(bytes: &[u8]) -> AppResult<Text> {
    let read = std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem_by_pages(bytes));
    let mut pages = match read {
        Ok(Ok(p)) => p,
        // Fichier que cette lecture ne comprend pas : ses pages sont regardées comme des images.
        _ => vec![],
    };
    let wanted: Vec<usize> = pages.iter().enumerate().filter(|(_, p)| is_bare(p)).map(|(i, _)| i).collect();
    if !pages.is_empty() && wanted.is_empty() {
        return Ok(Text { pages, ..Default::default() });
    }
    let mut scanned = false;
    let all = pages.is_empty();
    let seen = sight::read_pdf_pages(bytes, (!all).then_some(&wanted[..]), MAX_SCANNED, |i, t| {
        if pages.len() <= i {
            pages.resize(i + 1, String::new());
        }
        if t.chars().filter(|c| c.is_alphanumeric()).count() > pages[i].chars().filter(|c| c.is_alphanumeric()).count() {
            scanned = true;
            pages[i] = t;
        }
    });
    match seen {
        Ok(n) => Ok(Text { cut: if all { n > MAX_SCANNED } else { wanted.len() > MAX_SCANNED }, pages, scanned, image: None }),
        Err(_) if pages.iter().any(|p| !is_bare(p)) => Ok(Text { pages, ..Default::default() }),
        Err(e) => Err({
            log::warn!("pdf : {e}");
            let e = e.to_string().to_lowercase();
            AppError::msg(if e.contains("password") || e.contains("mot de passe") { "Ce PDF est protégé par un mot de passe." } else { "Ce PDF est abîmé, ou protégé." })
        }),
    }
}

/// Texte simple : UTF-8, UTF-16, ou l'ancien codage de Windows.
fn plain(bytes: &[u8]) -> String {
    match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0xFF, 0xFE, rest @ ..] => String::from_utf16_lossy(&rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        b => match std::str::from_utf8(b) {
            Ok(t) => t.to_string(),
            Err(_) => b.iter().map(|b| super::latin(*b)).collect(),
        },
    }
}

/// Word : des paragraphes dans un fichier compressé. Les pages sont celles de sa dernière impression à l'écran.
fn word(bytes: &[u8]) -> AppResult<Vec<String>> {
    use quick_xml::{events::Event, Reader};
    use std::io::Read;
    let bad = || AppError::msg("Je n'arrive pas à lire ce document Word.");
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| bad())?;
    let mut xml = String::new();
    z.by_name("word/document.xml").map_err(|_| bad())?.take(200_000_000).read_to_string(&mut xml).map_err(|_| bad())?;
    let mut r = Reader::from_str(&xml);
    let (mut pages, mut inside, mut cell) = (vec![String::new()], false, false);
    loop {
        let e = r.read_event().map_err(|_| bad())?;
        let page = pages.last_mut().unwrap();
        match &e {
            Event::Eof => break,
            Event::Start(t) | Event::Empty(t) => match t.name().as_ref() {
                "w:t" => inside = matches!(e, Event::Start(_)),
                "w:tab" => page.push(' '),
                "w:tc" => cell = true,
                "w:lastRenderedPageBreak" => pages.push(String::new()),
                "w:br" | "w:cr" => match t.try_get_attribute("w:type").ok().flatten().map(|a| a.value.as_ref() == "page") {
                    Some(true) => pages.push(String::new()),
                    _ => page.push('\n'),
                },
                _ => {}
            },
            Event::End(t) => match t.name().as_ref() {
                "w:t" => inside = false,
                "w:p" => page.push_str(if cell { " " } else { "\n\n" }),
                "w:tc" => {
                    cell = false;
                    page.push_str("| ");
                }
                "w:tr" => page.push('\n'),
                _ => {}
            },
            Event::Text(t) if inside => page.push_str(t),
            // « & », « < » et les lettres écrites par leur numéro.
            Event::GeneralRef(g) if inside => {
                let c = g.resolve_char_ref().ok().flatten().map(String::from).or_else(|| quick_xml::escape::resolve_predefined_entity(g).map(String::from));
                page.push_str(&c.unwrap_or_default());
            }
            _ => {}
        }
    }
    // Un saut de page est souvent écrit deux fois.
    if pages.len() > 1 {
        let kept: Vec<String> = pages.iter().filter(|p| !p.trim().is_empty()).cloned().collect();
        pages = if kept.is_empty() { vec![String::new()] } else { kept };
    }
    Ok(pages)
}

/// Recolle les lignes coupées par la largeur de la page, et garde les paragraphes.
fn tidy(page: &str) -> String {
    let mut out = String::with_capacity(page.len());
    for block in page.replace(['\r', '\u{ad}'], "").split("\n\n") {
        let mut text = String::new();
        for line in block.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty()) {
            if text.is_empty() {
                text = line;
                continue;
            }
            let last = text.chars().last().unwrap_or(' ');
            let next = line.chars().next().unwrap_or(' ');
            if last == '-' && next.is_lowercase() && text.chars().rev().nth(1).is_some_and(char::is_alphabetic) {
                // « rési-\nliation »
                text.pop();
                text.push_str(&line);
            } else if next.is_lowercase() || matches!(last, ',' | '(' | '’' | '\'') || (!matches!(last, '.' | ':' | ';' | '!' | '?' | '|') && text.lines().last().is_some_and(|l| l.chars().count() > 55)) {
                text.push(' ');
                text.push_str(&line);
            } else {
                text.push('\n');
                text.push_str(&line);
            }
        }
        if !text.is_empty() {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(&text);
        }
    }
    out
}

// ---------------- Côté Pulse ----------------

/// Fait lire un fichier. `hurry` : quelqu'un attend ; sinon, le lecteur passe après tout le monde.
pub fn read(path: &Path, hurry: bool) -> AppResult<Text> {
    let size = std::fs::metadata(path)?.len();
    if size > MAX_BYTES {
        return Err(AppError::msg("Ce fichier est trop gros pour moi."));
    }
    if cfg!(test) {
        return extract(path);
    }
    use std::process::{Command, Stdio};
    let mut c = Command::new(std::env::current_exe()?);
    c.arg(FLAG).arg(path).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x0800_0000;
        const BELOW: u32 = 0x4000;
        const IDLE: u32 = 0x40;
        c.creation_flags(NO_WINDOW | if hurry { BELOW } else { IDLE });
    }
    #[cfg(not(windows))]
    let _ = hurry;
    let mut child = c.spawn()?;
    let mut out = child.stdout.take().ok_or_else(|| AppError::msg("Lecteur muet"))?;
    let heard = std::thread::spawn(move || {
        use std::io::Read;
        let mut b = vec![];
        let _ = out.read_to_end(&mut b);
        b
    });
    let end = Instant::now() + Duration::from_secs(if hurry { 90 } else { 180 });
    while child.try_wait()?.is_none() {
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AppError::msg("Ce document est trop long à lire."));
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let said = heard.join().unwrap_or_default();
    let said = String::from_utf8_lossy(&said);
    let json = said.split_once(MARK).map(|(_, j)| j).ok_or_else(|| AppError::msg("Je n'arrive pas à lire ce fichier."))?;
    serde_json::from_str::<Result<Text, String>>(json)?.map_err(AppError::msg)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn sample(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("essai").join(name)
    }

    #[test]
    fn reads_a_pdf_page_by_page() {
        let t = read(&sample("bail.pdf"), true).unwrap();
        assert_eq!(t.pages.len(), 3);
        assert!(t.pages[0].contains("Le loyer mensuel est fixé à 640 € hors charges, payable d'avance le 5 de chaque mois."), "{}", t.pages[0]);
        // Une phrase coupée par la largeur de la page est recollée.
        assert!(t.pages[2].contains("par lettre recommandée avec accusé de réception"), "{}", t.pages[2]);
        assert!(!t.scanned && !t.cut);
    }

    #[test]
    fn reads_word_and_plain_text() {
        let t = read(&sample("notice.docx"), true).unwrap();
        let all = t.pages.join("\n");
        assert!(all.contains("Machine à café Bella & Co") && all.contains("Appuyez cinq secondes sur le bouton « Vapeur »"), "{all}");
        assert!(all.contains("Détartrage | tous les 3 mois"), "{all}");
        assert_eq!(plain(b"r\xe9sum\xe9 \x80"), "résumé €");
        assert_eq!(plain("été".as_bytes()), "été");
        assert_eq!(plain(&[0xFF, 0xFE, b'a', 0, 0xE9, 0]), "aé");
        assert!(word(b"PK pas un document").is_err());
    }

    #[test]
    fn joins_broken_lines() {
        assert_eq!(tidy("Le locataire peut rési-\nlier son bail\navec un mois.\n\n\nArticle 2\nLoyer : 640 €"), "Le locataire peut résilier son bail avec un mois.\n\nArticle 2\nLoyer : 640 €");
    }

    /// Un PDF qui n'est qu'une photo : Windows y lit le texte.
    #[cfg(windows)]
    #[test]
    fn reads_a_scanned_page() {
        let t = read(&sample("scan.pdf"), true).unwrap();
        println!("scan : {t:?}");
        assert!(t.scanned && t.pages.len() == 1);
        let all = t.pages[0].to_lowercase();
        assert!(all.contains("garantie") && all.contains("24 mois") && all.contains("ticket"), "{all}");
        let t = read(&sample("scan.png"), true).unwrap();
        assert!(t.pages[0].to_lowercase().contains("garantie"), "{t:?}");
    }
}
