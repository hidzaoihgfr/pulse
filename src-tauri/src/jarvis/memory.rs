//! La mémoire de Jarvis : ce que vous lui dites de vous, à l'écrit ou à la voix.
//!
//! Tout reste sur ce PC. Chaque souvenir est votre phrase, mot pour mot, visible et effaçable dans
//! Paramètres, Mémoire. Les messages reçus de l'autre Pulse n'y entrent jamais, et rien n'est joint
//! à un envoi à Claude.
use super::{command, facts::plural, tools::capital};
use crate::{
    db::Db,
    error::{AppError, AppResult},
    finance::norm,
    settings,
};
use chrono::{Local, TimeZone};
use regex::Regex;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::LazyLock;
use tauri::{AppHandle, Emitter, State};

const CONFIG: &str = "jarvis.memory";
/// Titre de ce qui est montré : jamais joint à un envoi à Claude.
pub const TITLE: &str = "Ce que je sais de vous";
/// Largement de quoi se connaître ; au-delà, la page ne se lirait plus.
const MOST: usize = 300;
/// Ce que l'IA locale relit à chaque question.
const TOLD: usize = 24;
const TOLD_CHARS: usize = 1400;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    /// Retenir de lui-même ce qui semble durable. Sinon, seulement sur demande.
    pub learn: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config { learn: true }
    }
}

pub fn config(db: &Db) -> Config {
    settings::get_raw(db, CONFIG).ok().flatten().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Qui vous êtes, vos proches.
    You,
    Taste,
    Game,
    Project,
    Habit,
}

impl Kind {
    const ALL: [Kind; 5] = [Kind::You, Kind::Taste, Kind::Game, Kind::Project, Kind::Habit];
    pub fn id(self) -> &'static str {
        match self {
            Kind::You => "vous",
            Kind::Taste => "gout",
            Kind::Game => "jeu",
            Kind::Project => "projet",
            Kind::Habit => "habitude",
        }
    }
    pub fn named(s: &str) -> Kind {
        Kind::ALL.into_iter().find(|k| k.id() == s).unwrap_or(Kind::You)
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Fact {
    pub id: i64,
    pub kind: String,
    pub text: String,
    /// "demande" : on le lui a demandé ; "entendu" : retenu au passage ; "page" : écrit dans la page.
    pub source: String,
    pub at: i64,
}

fn read(r: &rusqlite::Row) -> rusqlite::Result<Fact> {
    Ok(Fact { id: r.get(0)?, kind: r.get(1)?, text: r.get(2)?, source: r.get(3)?, at: r.get(4)? })
}

pub fn list(db: &Db) -> AppResult<Vec<Fact>> {
    let c = db.0.lock();
    let mut s = c.prepare_cached("SELECT id, kind, text, source, at FROM memory ORDER BY at DESC, id DESC")?;
    let r = s.query_map([], read)?.collect::<Result<_, _>>()?;
    Ok(r)
}

/// Mots qui portent le sens d'une phrase, sans accents ni pluriel.
fn keys(t: &str) -> Vec<String> {
    const EMPTY: &[&str] = &[
        "le", "la", "les", "un", "une", "des", "de", "du", "ce", "cet", "cette", "ces", "mon", "ma", "mes", "ton", "ta", "tes", "votre", "vos", "son", "sa", "ses", "je", "tu", "il", "elle", "on", "nous", "vous", "ils", "me", "te", "se",
        "moi", "toi", "que", "qui", "quoi", "quel", "quelle", "quels", "quelles", "est", "suis", "es", "sont", "ai", "as", "ont", "avez", "avoir", "etre", "et", "ou", "mais", "pour", "par", "sur", "dans", "avec", "sans", "au", "aux", "en",
        "ne", "pas", "plus", "bien", "tres", "comment", "quand", "combien", "pourquoi", "sais", "savez", "souviens", "rappelle", "rappelles", "appelle", "appelles", "dis", "fait", "faire", "jarvis", "chose", "choses", "encore", "aussi", "sait", "tout",
    ];
    norm(&t.replace('’', "'"))
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| (w.chars().count() > 2 || w.chars().all(|c| c.is_ascii_digit())) && !w.is_empty() && !EMPTY.contains(w))
        .map(|w| if w.chars().count() > 4 { w.trim_end_matches(['s', 'x']).to_string() } else { w.to_string() })
        .collect()
}

fn tidy(text: &str) -> String {
    let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
    capital(t.trim_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | ':' | '.' | '«' | '»' | '"')))
}

/// Retient une phrase. `None` : elle l'était déjà. Une version plus complète remplace l'ancienne.
pub fn add(db: &Db, kind: Kind, text: &str, source: &str) -> AppResult<Option<i64>> {
    let text: String = tidy(text).chars().take(240).collect();
    let words = keys(&text);
    if words.is_empty() {
        return Ok(None);
    }
    let known = list(db)?;
    let mut old = None;
    for f in &known {
        let k = keys(&f.text);
        if norm(&f.text) == norm(&text) || (words.iter().all(|w| k.contains(w)) && k.len() >= words.len()) {
            return Ok(None);
        }
        if k.iter().all(|w| words.contains(w)) {
            old = Some(f.id);
        }
    }
    let c = db.0.lock();
    if let Some(id) = old {
        c.execute("DELETE FROM memory WHERE id = ?1", [id])?;
    } else if known.len() >= MOST {
        return Err(AppError::msg("Ma mémoire est pleine : faites un peu de place dans Paramètres, Mémoire."));
    }
    c.execute("INSERT INTO memory (kind, text, source, at) VALUES (?1, ?2, ?3, ?4)", params![kind.id(), text, source, Local::now().timestamp()])?;
    Ok(Some(c.last_insert_rowid()))
}

/// Efface un souvenir, et le rend au cas où il faudrait le remettre.
pub fn forget(db: &Db, id: i64) -> AppResult<Option<Fact>> {
    let c = db.0.lock();
    let f = c.query_row("SELECT id, kind, text, source, at FROM memory WHERE id = ?1", [id], read).optional()?;
    c.execute("DELETE FROM memory WHERE id = ?1", [id])?;
    Ok(f)
}

pub fn restore(db: &Db, f: &Fact) -> AppResult<()> {
    db.0.lock().execute("INSERT OR REPLACE INTO memory (id, kind, text, source, at) VALUES (?1, ?2, ?3, ?4, ?5)", params![f.id, f.kind, f.text, f.source, f.at])?;
    Ok(())
}

/// Souvenirs qui répondent à ces mots, du plus proche au plus lointain.
pub fn find(db: &Db, about: &str) -> AppResult<Vec<Fact>> {
    let wanted = keys(about);
    let mut found: Vec<(usize, Fact)> = list(db)?
        .into_iter()
        .filter_map(|f| {
            let k = keys(&f.text);
            let n = wanted.iter().filter(|w| k.iter().any(|x| x == *w || (w.chars().count() > 4 && (x.starts_with(w.as_str()) || w.starts_with(x.as_str()) && x.chars().count() > 3)))).count();
            (n > 0).then_some((n, f))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    let best = found.first().map(|f| f.0).unwrap_or(0);
    Ok(found.into_iter().filter(|(n, _)| *n == best).map(|(_, f)| f).collect())
}

/// Ce que l'IA locale sait de l'utilisateur, à la suite de ses consignes.
pub fn about(db: &Db) -> String {
    let mut out = String::new();
    for f in list(db).unwrap_or_default().iter().take(TOLD) {
        if out.chars().count() + f.text.chars().count() > TOLD_CHARS {
            break;
        }
        out += &format!("\n- « {} »", f.text);
    }
    if let Some(g) = games(db) {
        out += &format!("\n- {g}");
    }
    out
}

/// Habitudes tirées des parties enregistrées : calculées à chaque fois, jamais gardées.
pub fn games(db: &Db) -> Option<String> {
    let names = habits(db).ok()?.0;
    (!names.is_empty()).then(|| format!("Joue surtout, ces 30 derniers jours, à {}.", names.join(", ")))
}

/// Jeux les plus joués du mois, et heure où il joue d'habitude.
fn habits(db: &Db) -> AppResult<(Vec<String>, Option<u32>)> {
    let since = Local::now().timestamp_millis() - 30 * 86_400_000;
    let c = db.0.lock();
    let mut s = c.prepare_cached("SELECT name, started_at, duration_secs FROM game_sessions WHERE started_at >= ?1 AND duration_secs >= 600")?;
    let rows: Vec<(String, i64, i64)> = s.query_map([since], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
    let mut time: Vec<(String, i64)> = vec![];
    let mut hours = [0u32; 24];
    for (name, at, secs) in &rows {
        match time.iter_mut().find(|t| t.0 == *name) {
            Some(t) => t.1 += secs,
            None => time.push((name.clone(), *secs)),
        }
        if let Some(d) = Local.timestamp_millis_opt(*at).single() {
            hours[chrono::Timelike::hour(&d) as usize] += 1;
        }
    }
    time.sort_by_key(|t| -t.1);
    // Une habitude : au moins cinq parties, dont une bonne part dans la même tranche de trois heures.
    let slot = (0..24).max_by_key(|h| (0..3).map(|k| hours[(h + k) % 24]).sum::<u32>()).unwrap_or(0);
    let inside: u32 = (0..3).map(|k| hours[(slot + k) % 24]).sum();
    let usual = (rows.len() >= 5 && inside as usize * 2 >= rows.len()).then_some(slot as u32);
    Ok((time.into_iter().take(3).map(|t| t.0).collect(), usual))
}

// ---------------- Reconnaître ce qui mérite d'être retenu ----------------

macro_rules! re {
    ($name:ident, $p:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($p).expect("motif valide"));
    };
}

fn flat(q: &str) -> String {
    norm(&q.replace('’', "'").replace('œ', "oe")).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// « Retiens que mon frère s'appelle Tom » : ce qu'il faut retenir.
pub fn asked(q: &str) -> Option<String> {
    re!(ASK, r"(?i)^\s*(?:ok\s+)?(?:jarvis\s*,?\s+)?(?:(?:tu peux|peux-tu|il faut que tu|je veux que tu|je voudrais que tu)\s+)?(?:retiens|retenir|retiennes|retenez|mémorise[rsz]?|memorise[rsz]?|souviens[- ]toi|te souvenir|te souviennes|rappelle[- ]toi|garde en (?:tête|mémoire|tete|memoire)|n['’]oublie(?:s|z)? (?:pas|jamais)|(?:sache|note)(?: bien)?)\s*(?:bien\s+)?(?:que\s+|qu['’]|:\s*|,\s*)(.+)$");
    let c = ASK.captures(q.trim())?;
    let t = tidy(&c[1]);
    // « Note que j'ai rendez-vous demain à 15 h » est un événement, et « … dépensé 8 € » une dépense : pas des souvenirs.
    let p = flat(q);
    let elsewhere = ["rendez-vous", "rdv", "reunion", "depens", "euro", "€", "paye "].iter().any(|w| p.contains(w));
    (!elsewhere && t.chars().count() > 3).then_some(t)
}

/// Phrase qui apprend quelque chose de durable, sans qu'on demande de la retenir.
pub fn notice(q: &str) -> Option<Kind> {
    let p = flat(q);
    let p = p.trim_start_matches("ok ").trim_start_matches("jarvis").trim_start_matches([',', ' ']);
    re!(START, r"^(?:(?:au fait|alors|bon|ben|bah|en fait|moi|tu sais|sinon|et|oui|non|d'ailleurs|franchement|perso|personnellement|par contre)[ ,]+)+");
    let p = START.replace(p, "").to_string();
    // Une question, un ordre, ou quelque chose du moment : pas un souvenir.
    re!(NOW, r"\b(?:aujourd'?hui|demain|hier|ce soir|ce matin|cet apres-midi|maintenant|tout a l'heure|la semaine prochaine|en ce moment|ce|cet|cette|ces|celui-la|celle-la|ca|cela|euros?|combien|est-ce que|quel(?:le)?s?|pourquoi|comment ca)\b");
    if q.contains('?') || p.split(' ').count() < 3 || NOW.is_match(&p) {
        return None;
    }
    re!(GAME, r"^(?:je joue (?:a |au |aux |beaucoup |souvent |surtout |tout le temps |principalement |pas mal )|mon jeu (?:prefere|favori)|mes jeux (?:preferes|favoris)|je suis (?:\w+ )?(?:sur|classe|rang|main) (?:\w+ )?(?:league|valorant|fortnite|roblox))");
    re!(PROJECT, r"^(?:(?:je|on|nous) (?:lance|lancons|prepare|preparons|monte|montons|cree|creons|developpe|developpons|construis|bosse|travaille|travaillons) (?:sur |un |une |ma |mon |mes |notre |nos |des |dans |chez |comme )|mon projet|mes projets|notre projet|(?:j'ai|on a) (?:un|le|pour) projet)");
    re!(HABIT, r"^(?:d'habitude|en general|generalement|tous les (?:jours|matins|midis|soirs|lundis|mardis|mercredis|jeudis|vendredis|samedis|dimanches|week-?ends)|toutes les (?:semaines|nuits)|chaque (?:jour|matin|midi|soir|semaine|lundi|mardi|mercredi|jeudi|vendredi|samedi|dimanche|week-?end)|le (?:matin|midi|soir|week-?end|lundi|mardi|mercredi|jeudi|vendredi|samedi|dimanche)),? (?:je|j'|on|nous)|^je (?:me (?:leve|couche|reveille)|mange|dors|m'entraine|fais du \w+|vais (?:a la|au|en) \w+) .*(?:tous les|toutes les|chaque|d'habitude|en general|vers|a \d+ ?h)");
    re!(TASTE, r"^(?:j'adore|j'aime|je deteste|je prefere|je kiffe|je n'aime pas|j'aime pas|je suis fan|je hais|j'ai horreur|je ne supporte pas|je supporte pas|(?:mon|ma|mes) \w+(?: \w+)? (?:prefere|favori)(?:e|s|es)?)\b");
    re!(YOU, r"^(?:je m'appelle|appelle[sz]?-moi|j'habite|je vis (?:a|en|au|avec)|je viens de (?:paris|\w+ille|\w+)$|je suis (?:etudiant|lyceen|collegien|allergique|vegetarien|vegan|ne|nee|gaucher|gauchere|droitier|en couple|marie|developpeu|apprenti|salarie|independant|auto-entrepreneur|a mon compte)|j'ai \d+ ans|mon anniversaire|(?:mon|ma|mes) (?:frere|soeur|pere|mere|parents|copain|copine|femme|mari|fils|fille|chien|chat|associe|associee|patron|patronne|meilleur ami|meilleure amie|pote|voiture|pc)\b.*\b(?:s'appelle|s'appellent|est|sont|a|c'est|fait|vient d[e']|habite|travaille|bosse|joue|aime|adore|deteste|prefere|lance)\b)");
    [(&*GAME, Kind::Game), (&*PROJECT, Kind::Project), (&*HABIT, Kind::Habit), (&*TASTE, Kind::Taste), (&*YOU, Kind::You)].into_iter().find(|(r, _)| r.is_match(&p)).map(|(_, k)| k)
}

/// Sorte de souvenir, pour une phrase qu'on a demandé de retenir.
pub fn sort(text: &str) -> Kind {
    let p = flat(text);
    notice(text).unwrap_or_else(|| match () {
        _ if p.contains(" jeu ") || p.contains("joue") => Kind::Game,
        _ if p.contains("projet") || p.contains("societe") || p.contains("boutique") => Kind::Project,
        _ if p.contains("prefere") || p.contains("aime") => Kind::Taste,
        _ => Kind::You,
    })
}

/// « Qu'est-ce que tu sais de moi ? », « tu te souviens de mon projet ? » : le sujet, vide pour tout.
pub fn recalls(q: &str) -> Option<String> {
    let p = flat(q);
    re!(ALL, r"\b(?:tu (?:sais|connais)|vous (?:savez|connaissez)|sais-tu|savez-vous|tu (?:as |te )?(?:retenu|rappelles|souviens)|as-tu retenu|vous (?:avez retenu|vous souvenez)) (?:\w+ )?(?:quoi )?(?:sur moi|de moi|a mon sujet|me concernant)\b|\bqu'est-ce que tu (?:as retenu|retiens)\b|\btu as retenu quoi\b|\b(?:ta|votre) memoire\b");
    re!(ONE, r"^(?:jarvis )?(?:est-ce que )?(?:tu te (?:souviens|rappelles)|vous vous souvenez|te souviens-tu) (?:de |du |des |d'|que |qu')(.+?)[ ?]*$");
    if ALL.is_match(&p) {
        return Some(String::new());
    }
    ONE.captures(&p).map(|c| c[1].trim().to_string())
}

/// « C'est quoi le prénom de mon frère ? », « comment s'appelle mon chien ? » : « frère », « chien ».
pub fn names(q: &str) -> Option<String> {
    let p = flat(q);
    re!(WHOSE, r"^(?:jarvis )?(?:(?:c'est quoi|quel est|dis[- ]moi|rappelle[- ]moi|tu connais|tu sais) (?:deja )?(?:le |son )?(?:pre)?nom (?:de |du |d')(?:mon |ma |mes )?|comment (?:il |elle )?s'appelle(?:nt)? (?:deja )?(?:mon |ma |mes )|(?:mon|ma|mes) )([a-z' -]+?)(?: s'appelle(?:nt)? comment)?(?: deja)?[ ?.]*$");
    let whose = WHOSE.captures(&p)?[1].to_string();
    // « Mon frère » tout seul ne demande rien.
    (p.contains("nom ") || p.contains("appel")).then_some(whose).filter(|w| w.split(' ').count() <= 3 && !w.contains("s'appel"))
}

/// « Mon frère s'appelle Tom » : « Tom ».
pub fn name_of(whose: &str, list: &[Fact]) -> Option<String> {
    re!(CALLED, r"(?i)^(?:mon|ma|mes) (.+?) s['’]appelle(?:nt)? (.+?)(?:[,.;(].*)?$");
    list.iter().find_map(|f| CALLED.captures(&f.text).filter(|c| flat(&c[1]) == whose).map(|c| c[2].trim().to_string()))
}

/// « Oublie que j'aime le café », « oublie ce que tu sais de mon frère » : ce qu'il faut effacer.
pub fn dropped(q: &str) -> Option<String> {
    re!(DROP, r"(?i)^\s*(?:ok\s+)?(?:jarvis\s*,?\s+)?(?:(?:tu peux|peux-tu)\s+)?oublie[rsz]?\s+(?:que\s+|qu['’]|(?:tout\s+)?ce que (?:tu sais|je t['’]ai dit|vous savez)\s*(?:sur|de|du|à propos de)?\s*)(.*)$");
    let c = DROP.captures(q.trim())?;
    let t = c[1].trim_matches(|c: char| !c.is_alphanumeric()).to_string();
    Some(if matches!(flat(&t).as_str(), "moi" | "tout" | "moi tout") { String::new() } else { t })
}

/// Ce que Jarvis en dit : quelques souvenirs, le reste à l'écran.
pub fn told(list: &[Fact]) -> String {
    let quote = |f: &Fact| format!("« {} »", f.text);
    match list {
        [] => "Pour l'instant, rien. Dites-moi « retiens que… », et je m'en souviendrai.".into(),
        [one] => format!("Vous m'avez dit : {}.", quote(one)),
        many => {
            let some = many.iter().take(3).map(quote).collect::<Vec<_>>().join(", ");
            let more = if many.len() > 3 { format!(" Et {} à l'écran.", plural(many.len() - 3, "autre chose", "autres choses")) } else { String::new() };
            format!("Vous m'avez dit : {some}.{more}")
        }
    }
}

// ---------------- Page ----------------

fn changed(app: &AppHandle) {
    let _ = app.emit("jarvis://changed", "memory");
}

#[tauri::command]
pub fn memory_state(db: State<'_, Db>) -> AppResult<Value> {
    let (games, hour) = habits(&db)?;
    Ok(json!({ "config": config(&db), "facts": list(&db)?, "games": games, "hour": hour }))
}

#[tauri::command]
pub fn memory_configure(app: AppHandle, db: State<'_, Db>, value: Config) -> AppResult<()> {
    settings::set_raw(&db, CONFIG, &serde_json::to_value(value)?)?;
    changed(&app);
    Ok(())
}

#[tauri::command]
pub fn memory_add(app: AppHandle, db: State<'_, Db>, text: String) -> AppResult<()> {
    if command::asks_messages(&text) || tidy(&text).chars().count() < 3 {
        return Err(AppError::msg("Écrivez une phrase, par exemple « Mon jeu préféré est Rocket League »."));
    }
    add(&db, sort(&text), &text, "page")?.ok_or_else(|| AppError::msg("Jarvis le savait déjà."))?;
    changed(&app);
    Ok(())
}

#[tauri::command]
pub fn memory_forget(app: AppHandle, db: State<'_, Db>, id: i64) -> AppResult<()> {
    forget(&db, id)?;
    changed(&app);
    Ok(())
}

#[tauri::command]
pub fn memory_clear(app: AppHandle, db: State<'_, Db>) -> AppResult<()> {
    db.0.lock().execute("DELETE FROM memory", [])?;
    changed(&app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jarvis::tools::tests::temp_db;

    #[test]
    fn keeps_what_it_is_told() {
        for (q, want) in [
            ("Retiens que mon frère s'appelle Tom.", "Mon frère s'appelle Tom"),
            ("Jarvis, souviens-toi que je suis allergique aux noix", "Je suis allergique aux noix"),
            ("N'oublie pas que je déteste le café", "Je déteste le café"),
            ("Note que mon PC est branché sur la box", "Mon PC est branché sur la box"),
            ("Tu peux retenir que j'habite à Lille ?", "J'habite à Lille ?"),
        ] {
            assert_eq!(asked(q).as_deref(), Some(want), "{q}");
        }
        for q in ["Note que j'ai rendez-vous demain à 15 h", "Retiens", "Ajoute une dépense de 25 €", "Note 25 euros au resto"] {
            assert_eq!(asked(q), None, "{q}");
        }
    }

    #[test]
    fn remembers_names() {
        let list = [Fact { id: 1, kind: "vous".into(), text: "Mon frère s'appelle Tom, il a 12 ans".into(), source: "demande".into(), at: 0 }];
        for q in ["C'est quoi le prénom de mon frère ?", "Comment s'appelle mon frère ?", "Mon frère s'appelle comment ?", "Quel est le nom de mon frère ?", "Jarvis, comment s'appelle mon frère déjà ?"] {
            assert_eq!(names(&q.replace("Jarvis, ", "")).and_then(|w| name_of(&w, &list)).as_deref(), Some("Tom"), "{q}");
        }
        for q in ["Mon frère s'appelle Tom.", "Mon frère", "C'est quoi le nom de ce jeu qui sort demain sur PC ?", "Comment tu t'appelles ?", "Comment s'appelle ma sœur ?"] {
            assert_eq!(names(q).and_then(|w| name_of(&w, &list)), None, "{q}");
        }
    }

    #[test]
    fn notices_what_lasts() {
        for (q, want) in [
            ("Je joue surtout à Rocket League.", Kind::Game),
            ("Au fait, mon jeu préféré c'est Minecraft.", Kind::Game),
            ("On lance une société d'e-commerce à deux.", Kind::Project),
            ("Je travaille sur une appli de bureau.", Kind::Project),
            ("J'adore le rap français.", Kind::Taste),
            ("Moi, je déteste les champignons.", Kind::Taste),
            ("Tous les mardis, je vais à la salle.", Kind::Habit),
            ("Je me lève à 7 h en général.", Kind::Habit),
            ("Je m'appelle Léa.", Kind::You),
            ("Mon chien s'appelle Pixel.", Kind::You),
            ("Ma sœur vient d'ouvrir un restaurant à Nantes.", Kind::You),
        ] {
            assert_eq!(notice(q), Some(want), "{q}");
        }
        for q in ["J'adore cette musique.", "J'adore ce jeu.", "J'aime bien ça.", "Je joue à quoi ce soir ?", "Combien je dépense ?", "Mets la musique.", "Je vais au cinéma demain.", "J'ai dépensé 12 euros.", "Il fait beau.", "Merci."] {
            assert_eq!(notice(q), None, "{q}");
        }
    }

    #[test]
    fn understands_questions_about_itself() {
        for (q, want) in [("Qu'est-ce que tu sais de moi ?", ""), ("Tu as retenu quoi sur moi ?", ""), ("Tu te souviens de mon projet ?", "mon projet"), ("Est-ce que tu te rappelles que j'ai un chien ?", "j'ai un chien")] {
            assert_eq!(recalls(q).as_deref(), Some(want), "{q}");
        }
        assert_eq!(recalls("Qu'est-ce que tu sais faire ?"), None);
        for (q, want) in [("Oublie que j'aime le café.", "j'aime le café"), ("Oublie ce que tu sais sur mon frère", "mon frère"), ("Oublie tout ce que tu sais de moi", ""), ("Jarvis, oublie que je suis allergique aux noix", "je suis allergique aux noix")] {
            assert_eq!(dropped(q).as_deref(), Some(want), "{q}");
        }
        assert_eq!(dropped("Oublie la dépense Sushi"), None);
    }

    #[test]
    fn remembers_once_and_forgets_for_good() {
        let (db, dir) = temp_db();
        let id = add(&db, Kind::Taste, "j'adore le rap", "entendu").unwrap().unwrap();
        assert_eq!(add(&db, Kind::Taste, "J’adore le rap.", "entendu").unwrap(), None, "déjà su");
        // Plus précis : l'ancien souvenir laisse la place.
        let id2 = add(&db, Kind::Taste, "J'adore le rap français des années 90", "entendu").unwrap().unwrap();
        assert!(id2 != id && list(&db).unwrap().len() == 1);
        add(&db, Kind::You, "Mon frère s'appelle Tom", "demande").unwrap();
        assert_eq!(find(&db, "comment s'appelle mon frère ?").unwrap()[0].text, "Mon frère s'appelle Tom");
        assert!(find(&db, "mon vélo").unwrap().is_empty());
        assert!(about(&db).contains("« Mon frère s'appelle Tom »"));
        let f = forget(&db, id2).unwrap().unwrap();
        assert_eq!(list(&db).unwrap().len(), 1);
        restore(&db, &f).unwrap();
        assert_eq!(told(&list(&db).unwrap()), "Vous m'avez dit : « Mon frère s'appelle Tom », « J'adore le rap français des années 90 ».");
        assert!(told(&[]).contains("retiens que"));
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }
}
