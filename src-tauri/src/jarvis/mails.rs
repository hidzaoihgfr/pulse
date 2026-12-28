//! Les mails importants : ceux que Gmail juge importants et qui ne sont pas lus. L'expéditeur et l'objet, rien d'autre.
//!
//! La boîte est ouverte en lecture seule : rien n'y est envoyé, effacé, ni marqué comme lu. Le contenu des mails n'est
//! jamais demandé, et aucune IA ne voit ce qui est montré ici. L'adresse et le mot de passe restent dans le coffre-fort de Windows.
use super::facts::{plural, Block};
use super::{documents, Answer};
use crate::{
    db::Db,
    error::{AppError, AppResult},
    finance::norm,
    secrets,
};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

const SECRET: &str = "gmail.account";
const HOST: &str = "imap.gmail.com";
const PORT: u16 = 993;
pub const TITLE: &str = "Mails importants";
const MOST: usize = 5;
const INBOX: &str = "https://mail.google.com/mail/u/";

#[derive(Serialize, Deserialize, Clone)]
struct Account {
    address: String,
    password: String,
}

fn account() -> Option<Account> {
    secrets::get(SECRET).ok().flatten().and_then(|s| serde_json::from_str(&s).ok())
}

pub fn is_linked() -> bool {
    account().is_some()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mail {
    pub from: String,
    pub subject: String,
}

/// Mails importants non lus : les derniers, et combien il y en a.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct News {
    pub count: usize,
    pub list: Vec<Mail>,
}

// ---------------- Lecture ----------------

trait Wire: Read + Write + Send {}
impl<T: Read + Write + Send> Wire for T {}

/// Conversation avec la boîte aux lettres : une commande, sa réponse.
struct Imap {
    wire: Box<dyn Wire>,
    buf: Vec<u8>,
    n: u32,
}

const LONGEST: usize = 400_000;

impl Imap {
    fn connect() -> AppResult<Imap> {
        #[cfg(feature = "essai")]
        if let Ok(a) = std::env::var("PULSE_GMAIL") {
            return Imap::over(Box::new(TcpStream::connect(a)?));
        }
        let away = || AppError::msg("Gmail ne répond pas. Vérifiez la connexion à internet.");
        let address = (HOST, PORT).to_socket_addrs().map_err(|_| away())?.next().ok_or_else(away)?;
        let s = TcpStream::connect_timeout(&address, Duration::from_secs(8)).map_err(|_| away())?;
        s.set_read_timeout(Some(Duration::from_secs(15)))?;
        s.set_write_timeout(Some(Duration::from_secs(10)))?;
        let tls = native_tls::TlsConnector::new().and_then(|c| c.connect(HOST, s).map_err(|e| match e {
            native_tls::HandshakeError::Failure(e) => e,
            native_tls::HandshakeError::WouldBlock(_) => unreachable!("connexion bloquante"),
        }));
        Imap::over(Box::new(tls.map_err(|_| away())?))
    }

    fn over(wire: Box<dyn Wire>) -> AppResult<Imap> {
        let mut i = Imap { wire, buf: vec![], n: 0 };
        let hello = i.line()?;
        if hello.starts_with(b"* OK") { Ok(i) } else { Err(AppError::msg("Gmail ne répond pas comme prévu.")) }
    }

    fn fill(&mut self) -> AppResult<()> {
        let mut b = [0u8; 8192];
        let n = self.wire.read(&mut b)?;
        if n == 0 || self.buf.len() > LONGEST {
            return Err(AppError::msg("Gmail a coupé la conversation."));
        }
        self.buf.extend_from_slice(&b[..n]);
        Ok(())
    }

    /// Une réponse entière. Un texte annoncé par sa longueur (« {120} ») est gardé avec sa ligne.
    fn line(&mut self) -> AppResult<Vec<u8>> {
        let mut out: Vec<u8> = vec![];
        loop {
            let end = loop {
                match self.buf.windows(2).position(|w| w == b"\r\n") {
                    Some(i) => break i,
                    None => self.fill()?,
                }
            };
            let l: Vec<u8> = self.buf.drain(..end + 2).collect();
            out.extend_from_slice(&l[..end]);
            let more = l[..end].strip_suffix(b"}").and_then(|t| t.iter().rposition(|b| *b == b'{').map(|i| &t[i + 1..])).and_then(|d| std::str::from_utf8(d).ok()?.parse::<usize>().ok());
            let Some(n) = more.filter(|n| *n < LONGEST) else { return Ok(out) };
            while self.buf.len() < n {
                self.fill()?;
            }
            out.push(b'\n');
            out.extend(self.buf.drain(..n));
        }
    }

    /// Envoie une commande et renvoie ses réponses. Une erreur porte le texte de Gmail.
    fn ask(&mut self, command: &str) -> Result<Vec<Vec<u8>>, AppError> {
        self.n += 1;
        let tag = format!("p{}", self.n);
        self.wire.write_all(format!("{tag} {command}\r\n").as_bytes())?;
        self.wire.flush()?;
        let mut out = vec![];
        loop {
            let l = self.line()?;
            if let Some(rest) = l.strip_prefix(format!("{tag} ").as_bytes()) {
                return if rest.starts_with(b"OK") { Ok(out) } else { Err(AppError::msg(String::from_utf8_lossy(rest).into_owned())) };
            }
            out.push(l);
        }
    }
}

fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn open(a: &Account) -> AppResult<Imap> {
    let mut i = Imap::connect()?;
    i.ask(&format!("LOGIN {} {}", quoted(&a.address), quoted(&a.password))).map_err(|e| {
        let t = e.to_string().to_lowercase();
        AppError::msg(if t.contains("application-specific") {
            "Google veut un « mot de passe d'application », pas celui de votre compte."
        } else if t.contains("invalid credentials") || t.contains("authenticationfailed") {
            "Google refuse ce mot de passe. Il doit s'agir d'un « mot de passe d'application » de seize lettres."
        } else if t.contains("web browser") {
            "Google demande une vérification : ouvrez Gmail dans votre navigateur, puis réessayez."
        } else {
            "Google a refusé la connexion. Réessayez dans un instant."
        })
    })?;
    // En lecture seule : Gmail refuserait toute modification.
    i.ask("EXAMINE INBOX")?;
    Ok(i)
}

fn find(i: &mut Imap, query: &str) -> AppResult<Vec<u32>> {
    let r = i.ask(&format!("UID SEARCH X-GM-RAW {}", quoted(query)))?;
    let mut out: Vec<u32> = r.iter().filter_map(|l| std::str::from_utf8(l).ok()?.strip_prefix("* SEARCH")).flat_map(|l| l.split_whitespace().filter_map(|n| n.parse().ok()).collect::<Vec<_>>()).collect();
    out.sort_unstable();
    Ok(out)
}

fn read(a: &Account) -> AppResult<News> {
    let mut i = open(a)?;
    let mut ids = find(&mut i, "in:inbox is:unread newer_than:3d {is:important is:starred}")?;
    // Le tri « important » de Gmail peut être désactivé : on se rabat sur l'onglet principal.
    if ids.is_empty() && find(&mut i, "is:important newer_than:60d")?.is_empty() {
        ids = find(&mut i, "in:inbox is:unread newer_than:2d category:primary")?;
    }
    let mut news = News { count: ids.len(), list: vec![] };
    if !ids.is_empty() {
        let last: Vec<String> = ids.iter().rev().take(MOST).map(|n| n.to_string()).collect();
        // PEEK : le mail reste non lu.
        let r = i.ask(&format!("UID FETCH {} (UID BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)])", last.join(",")))?;
        let mut found: Vec<(u32, Mail)> = r.iter().filter(|l| l.starts_with(b"* ")).filter_map(|l| parse(l)).collect();
        found.sort_by_key(|m| std::cmp::Reverse(m.0));
        news.list = found.into_iter().map(|(_, m)| m).collect();
    }
    let _ = i.ask("LOGOUT");
    Ok(news)
}

fn parse(l: &[u8]) -> Option<(u32, Mail)> {
    let t = l.iter().map(|b| super::latin(*b)).collect::<String>();
    let uid = t.split_once("UID ")?.1.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
    // En-têtes : une ligne qui commence par une espace continue la précédente.
    let raw = &l[l.iter().position(|b| *b == b'\n')? + 1..];
    let head = String::from_utf8(raw.to_vec()).unwrap_or_else(|_| raw.iter().map(|b| super::latin(*b)).collect()).replace("\r\n ", " ").replace("\r\n\t", " ");
    let field = |k: &str| head.lines().find_map(|l| l.get(..k.len()).filter(|s| s.eq_ignore_ascii_case(k)).map(|_| decode(l[k.len()..].trim()))).unwrap_or_default();
    let from = field("From:");
    let name = match from.split_once('<') {
        Some((n, a)) if n.trim().trim_matches('"').is_empty() => a.trim_end_matches('>').to_string(),
        Some((n, _)) => n.trim().trim_matches('"').replace("\\\"", "\"").to_string(),
        None => from,
    };
    let subject = field("Subject:");
    Some((uid, Mail { from: cut(&name, 60), subject: if subject.is_empty() { "(sans objet)".into() } else { cut(&subject, 140) } }))
}

/// Une ligne propre : sans retour, ni caractère invisible qui tromperait l'œil.
fn cut(t: &str, most: usize) -> String {
    let t: String = t.chars().filter(|c| !c.is_control() && !matches!(*c as u32, 0x200B..=0x200F | 0x202A..=0x202E | 0x2066..=0x2069 | 0xFEFF)).collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() > most { format!("{}…", t.chars().take(most).collect::<String>().trim_end()) } else { t }
}

/// En-tête codé (« =?UTF-8?Q?R=C3=A9union?= »).
fn decode(t: &str) -> String {
    let mut out = String::new();
    let mut rest = t;
    let mut coded = false;
    while let Some(i) = rest.find("=?") {
        let before = &rest[..i];
        // Entre deux morceaux codés, l'espace ne compte pas.
        if !(coded && before.trim().is_empty()) {
            out.push_str(before);
        }
        let parts: Vec<&str> = rest[i + 2..].splitn(4, '?').collect();
        let word = match &parts[..] {
            [set, how, text, tail] if tail.starts_with('=') && how.len() == 1 => bytes(how, text).map(|b| (letters(set, &b), &tail[1..])),
            _ => None,
        };
        match word {
            Some((w, tail)) => {
                out.push_str(&w);
                rest = tail;
                coded = true;
            }
            None => {
                out.push_str("=?");
                rest = &rest[i + 2..];
                coded = false;
            }
        }
    }
    out.push_str(rest);
    out
}

fn bytes(how: &str, text: &str) -> Option<Vec<u8>> {
    if how.eq_ignore_ascii_case("b") {
        return base64::engine::general_purpose::STANDARD_NO_PAD.decode(text.trim_end_matches('=')).ok();
    }
    let t = text.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < t.len() {
        match t[i] {
            b'_' => out.push(b' '),
            b'=' => {
                out.push(u8::from_str_radix(text.get(i + 1..i + 3)?, 16).ok()?);
                i += 2;
            }
            b => out.push(b),
        }
        i += 1;
    }
    Some(out)
}

fn letters(set: &str, b: &[u8]) -> String {
    let set = set.split('*').next().unwrap_or("").to_lowercase();
    if matches!(set.as_str(), "iso-8859-1" | "iso-8859-15" | "windows-1252" | "latin1") { b.iter().map(|b| if set.ends_with("15") && *b == 0xA4 { '€' } else { super::latin(*b) }).collect() } else { String::from_utf8_lossy(b).into_owned() }
}

/// Mails importants non lus. `None` : aucune boîte n'est reliée.
pub async fn news() -> AppResult<Option<News>> {
    let Some(a) = account() else { return Ok(None) };
    tauri::async_runtime::spawn_blocking(move || read(&a)).await.map_err(|e| AppError::msg(e.to_string()))?.map(Some)
}

/// Ce que Jarvis en dit : la phrase, qui ne nomme personne, et le détail, seulement affiché.
pub fn told(n: &News) -> (String, Option<Block>) {
    if n.count == 0 {
        return ("Aucun mail important ne vous attend.".into(), None);
    }
    let mut b = Block::new(TITLE);
    for m in &n.list {
        b.line(m.from.clone(), m.subject.clone());
    }
    b.link = Some(INBOX.into());
    let text = if n.count == 1 { "Un mail important vous attend.".to_string() } else { format!("{} vous attendent.", plural(n.count, "mail important", "mails importants")) };
    (text, Some(b))
}

/// De même à voix haute, avec les noms et les objets, si la lecture en est permise.
pub fn read_out(n: &News) -> String {
    let (text, _) = told(n);
    let list: Vec<String> = n.list.iter().take(3).map(|m| format!("{} : {}.", m.from, m.subject.trim_end_matches(['.', '!', '?']))).collect();
    format!("{text} {}", list.join(" "))
}

// ---------------- À la demande ----------------

/// « J'ai des mails importants ? » Mais ni « ouvre Gmail », ni « écris un mail ».
pub fn asks(question: &str) -> bool {
    let p = format!(" {} ", norm(&question.replace('’', "'")).split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "));
    let has = |l: &[&str]| l.iter().any(|w| p.contains(&format!(" {w} ")));
    has(&["mail", "mails", "e mail", "e mails", "email", "emails", "courriel", "courriels", "gmail"])
        && !has(&["ouvre", "ouvrir", "ouvrez", "lance", "ecris", "ecrire", "ecrivez", "envoie", "envoyer", "envoyez", "reponds", "repondre", "supprime", "efface", "note", "ajoute", "dans discord", "relie", "relier", "connecte"])
        && (has(&["ai", "a", "recu", "nouveau", "nouveaux", "important", "importants", "lis", "lire", "montre", "quels", "non lus", "quoi", "qui", "regarde", "verifie", "attend", "attendent", "combien"]) || p.split_whitespace().count() <= 3)
}

pub async fn answer(app: &AppHandle) -> AppResult<Answer> {
    let say = |text: String| Answer { text, by: "pulse", private: true, ..Default::default() };
    super::step(app, "Je regarde vos mails…");
    Ok(match news().await {
        Ok(None) => Answer { private: false, ..say("Je n'ai pas accès à vos mails. Ça se relie dans Paramètres, Connexions.".into()) },
        Ok(Some(n)) => {
            let (text, block) = told(&n);
            let aloud = documents::config(&app.state::<Db>()).aloud.then(|| read_out(&n));
            Answer { blocks: block.into_iter().collect(), aloud, ..say(text) }
        }
        Err(e) => Answer { private: false, ..say(e.to_string()) },
    })
}

// ---------------- Commandes ----------------

#[tauri::command]
pub fn mails_state() -> Value {
    json!({ "linked": is_linked(), "address": account().map(|a| a.address).unwrap_or_default() })
}

/// Relie la boîte, après un essai de connexion. Rien n'est gardé si Google refuse.
#[tauri::command]
pub async fn mails_link(app: AppHandle, address: String, password: String) -> AppResult<Value> {
    let address = address.trim().to_lowercase();
    // Google l'affiche par groupes de quatre lettres.
    let password: String = password.chars().filter(|c| !c.is_whitespace()).collect();
    if !address.contains('@') || address.chars().any(char::is_control) {
        return Err(AppError::msg("Cette adresse n'a pas l'air complète."));
    }
    if password.len() != 16 || !password.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(AppError::msg("Le mot de passe d'application fait seize lettres. Celui de votre compte ne convient pas."));
    }
    let a = Account { address, password };
    let n = {
        let a = a.clone();
        tauri::async_runtime::spawn_blocking(move || read(&a)).await.map_err(|e| AppError::msg(e.to_string()))??
    };
    secrets::set(SECRET, &serde_json::to_string(&a)?)?;
    let _ = app.emit("jarvis://changed", "mails");
    Ok(json!({ "count": n.count }))
}

#[tauri::command]
pub fn mails_unlink(app: AppHandle) -> AppResult<()> {
    secrets::delete(SECRET)?;
    let _ = app.emit("jarvis://changed", "mails");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// Fausse boîte : répond comme Gmail, et garde ce qui lui est demandé.
    fn fake(important: &'static str, primary: &'static str) -> (String, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = l.local_addr().unwrap().to_string();
        let seen = Arc::new(Mutex::new(vec![]));
        let log = seen.clone();
        std::thread::spawn(move || {
            use std::io::BufRead;
            let (s, _) = l.accept().unwrap();
            let mut w = s.try_clone().unwrap();
            w.write_all(b"* OK Gimap ready\r\n").unwrap();
            for line in std::io::BufReader::new(s).lines() {
                let Ok(line) = line else { return };
                let (tag, cmd) = line.split_once(' ').unwrap();
                log.lock().unwrap().push(cmd.to_string());
                let head = |from: &str, subject: &str| format!("From: {from}\r\nSubject: {subject}\r\n\r\n");
                let r = if cmd.starts_with("LOGIN") && !cmd.contains("abcdefghijklmnop") {
                    format!("{tag} NO [AUTHENTICATIONFAILED] Invalid credentials (Failure)\r\n")
                } else if cmd.contains("is:unread newer_than:3d") {
                    format!("* SEARCH {important}\r\n{tag} OK SEARCH completed (Success)\r\n")
                } else if cmd.contains("category:primary") {
                    format!("* SEARCH {primary}\r\n{tag} OK SEARCH completed (Success)\r\n")
                } else if cmd.contains("is:important") {
                    format!("* SEARCH\r\n{tag} OK SEARCH completed (Success)\r\n")
                } else if cmd.starts_with("UID FETCH") {
                    let a = head("\"=?UTF-8?Q?H=C3=A9l=C3=A8ne_Garnier?=\" <h@exemple.fr>", "=?UTF-8?B?w4l0YXQgZGVzIGxpZXV4?=\r\n =?UTF-8?Q?_:_mardi_=C3=A0_9_h?=");
                    let b = head("=?iso-8859-1?Q?Banque_Zell=E9?= <noreply@exemple.fr>", "Votre relev\u{e9} est pr\u{ea}t");
                    format!("* 3 FETCH (UID 41 BODY[HEADER.FIELDS (FROM SUBJECT)] {{{}}}\r\n{a})\r\n* 9 FETCH (UID 57 BODY[HEADER.FIELDS (FROM SUBJECT)] {{{}}}\r\n{b})\r\n{tag} OK Success\r\n", a.len(), b.len())
                } else {
                    format!("* FLAGS (\\Seen)\r\n{tag} OK fait\r\n")
                };
                w.write_all(r.as_bytes()).unwrap();
            }
        });
        (at, seen)
    }

    /// La même lecture que `read`, vers la fausse boîte.
    fn read_at(at: &str, password: &str) -> AppResult<News> {
        let _one = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("PULSE_GMAIL", at);
        read(&Account { address: "moi@exemple.fr".into(), password: password.into() })
    }
    static LOCK: Mutex<()> = Mutex::new(());

    #[cfg(feature = "essai")]
    #[test]
    fn reads_without_touching_anything() {
        let (at, seen) = fake("41 57", "");
        let n = read_at(&at, "abcdefghijklmnop").unwrap();
        assert_eq!(n.count, 2);
        assert_eq!(n.list, [Mail { from: "Banque Zellé".into(), subject: "Votre relevé est prêt".into() }, Mail { from: "Hélène Garnier".into(), subject: "État des lieux : mardi à 9 h".into() }]);
        let seen = seen.lock().unwrap().clone();
        assert!(seen.contains(&"EXAMINE INBOX".to_string()) && seen.iter().any(|c| c.contains("BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)]")));
        for w in ["SELECT", "STORE", "COPY", "MOVE", "EXPUNGE", "APPEND", "DELETE", "BODY[TEXT]", "RFC822"] {
            assert!(!seen.iter().any(|c| c.to_uppercase().split_whitespace().any(|x| x == w)), "{w} : {seen:?}");
        }
        // Sans le tri de Gmail, l'onglet principal.
        let (at, _) = fake("", "41 57");
        assert_eq!(read_at(&at, "abcdefghijklmnop").unwrap().count, 2);
        let (at, _) = fake("", "");
        assert_eq!(read_at(&at, "abcdefghijklmnop").unwrap(), News::default());
        let (at, _) = fake("", "");
        assert!(read_at(&at, "mauvais").unwrap_err().to_string().contains("mot de passe d'application"));
    }

    #[test]
    fn tells_without_naming_anyone() {
        let n = News { count: 7, list: vec![Mail { from: "Hélène Garnier".into(), subject: "État des lieux".into() }] };
        let (text, b) = told(&n);
        assert_eq!(text, "7 mails importants vous attendent.");
        assert_eq!(b.unwrap().lines[0].label, "Hélène Garnier");
        assert!(read_out(&n).contains("Hélène Garnier : État des lieux."));
        assert_eq!(told(&News::default()).0, "Aucun mail important ne vous attend.");
        assert_eq!(cut("a\u{202e}b\r\nc", 9), "abc");
    }

    #[test]
    fn knows_when_mails_are_meant() {
        for q in ["J'ai des mails importants ?", "Lis mes mails", "Quoi de neuf dans Gmail ?", "Mes mails", "Qui m'a envoyé un mail ?"] {
            assert!(asks(q), "{q}");
        }
        for q in ["Ouvre Gmail", "Écris un mail à Tom", "J'ai des messages ?", "Ajoute un rappel : répondre au mail de Tom", "Envoie un mail"] {
            assert!(!asks(q), "{q}");
        }
    }

    /// Le vrai serveur de Google répond, et connaît la recherche de Gmail. Aucun compte n'est utilisé.
    #[test]
    #[ignore]
    fn live_gmail_answers() {
        let mut i = Imap::connect().unwrap();
        let r = i.ask("CAPABILITY").unwrap();
        assert!(r.iter().any(|l| String::from_utf8_lossy(l).contains("X-GM-EXT-1")), "{r:?}");
    }
}
