//! Ce que Jarvis dit de lui-même : le point du matin, et une alerte quand le PC chauffe ou que le
//! disque se remplit. Toujours par écrit, avec un bouton pour l'écouter. Jamais pendant un jeu ni un
//! film, et un seul interrupteur coupe tout.
use super::facts::{gigabytes, Block};
use super::intent::Call;
use super::{documents, mails, memory, outside, phrases, tools, window, JarvisState};
use crate::{db::Db, desktop, error::AppResult, finance::norm, games, pc, settings, system};
use chrono::{DateTime, Datelike, Local, NaiveDate, Timelike};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};

const CONFIG: &str = "jarvis.initiatives";
const PAST: &str = "jarvis.initiatives.past";
/// Au-delà, une carte graphique chauffe trop pour ne rien faire d'autre qu'afficher le bureau.
const HOT: f32 = 85.0;
/// Pendant une partie elle travaille dur : ce n'est anormal que bien plus haut.
const HOT_IN_GAME: f64 = 90.0;
/// Minutes de suite avant de s'inquiéter.
const HOT_FOR: u32 = 3;
/// La même alerte ne revient pas avant ce délai, en jours.
const DISK_AGAIN: i64 = 4;
const HEAT_AGAIN: i64 = 1;
const EVERY: Duration = Duration::from_secs(60);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    /// L'interrupteur général.
    pub enabled: bool,
    pub morning: bool,
    pub heat: bool,
    pub disk: bool,
    /// Les mails importants dans le point du matin, si une boîte est reliée.
    pub mails: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config { enabled: true, morning: true, heat: true, disk: true, mails: true }
    }
}

pub fn config(db: &Db) -> Config {
    settings::get_raw(db, CONFIG).ok().flatten().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

/// Tout couper, ou tout remettre. Renvoie l'ancien réglage.
pub fn switch(app: &AppHandle, on: bool) -> AppResult<bool> {
    let db = app.state::<Db>();
    let old = config(&db);
    settings::set_raw(&db, CONFIG, &json!(Config { enabled: on, ..old.clone() }))?;
    let _ = app.emit("jarvis://changed", "initiatives");
    Ok(old.enabled)
}

/// Ce qui a déjà été dit, et quel jour.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
struct Past {
    morning: Option<NaiveDate>,
    /// « chaleur », « disque C » : dernier jour.
    said: HashMap<String, NaiveDate>,
}

impl Past {
    fn may(&self, key: &str, today: NaiveDate, days: i64) -> bool {
        self.said.get(key).map(|d| (today - *d).num_days() >= days).unwrap_or(true)
    }
}

fn past(db: &Db) -> Past {
    settings::get_raw(db, PAST).ok().flatten().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

/// Mot de Jarvis, affiché dans sa barre.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    /// "matin", "chaleur" ou "disque"
    pub kind: &'static str,
    pub text: String,
    pub blocks: Vec<Block>,
    /// À dire à voix haute, si ce n'est pas le texte affiché.
    pub aloud: Option<String>,
}

// ---------------- Le point du matin ----------------

/// Assez tôt pour être un matin, et pas encore fait aujourd'hui.
fn is_morning(now: DateTime<Local>, last: Option<NaiveDate>) -> bool {
    (5..12).contains(&now.hour()) && last != Some(now.date_naive())
}

/// Habitudes du jour, avec ses mots : « Tous les mardis, je vais à la salle ».
fn habits_of(facts: &[memory::Fact], day: &str) -> Vec<String> {
    facts.iter().filter(|f| f.kind == "habitude" && norm(&f.text).split(|c: char| !c.is_alphanumeric()).any(|w| w.trim_end_matches('s') == day)).map(|f| f.text.clone()).take(2).collect()
}

/// Météo, agenda, état du PC : en trois ou quatre phrases, tout est calculé par Pulse.
pub async fn morning(app: &AppHandle) -> Notice {
    let now = Local::now();
    let db = app.state::<Db>();
    let name = super::user_name(&db);
    let hello = if now.hour() < 18 { "Bonjour" } else { "Bonsoir" };
    let mut aloud = None;
    let mut said = vec![if name.trim().is_empty() { format!("{hello}.") } else { format!("{hello} {}.", name.trim()) }];
    let mut blocks = vec![];
    let sky = outside::config(&db);
    if sky.enabled && sky.place.is_some() {
        if let Ok(b) = tools::run(app, &Call::new(outside::WEATHER, json!({ "jour": "aujourdhui" }))).await {
            if !b.lines.is_empty() {
                said.push(b.headline.clone());
                blocks.push(b);
            }
        }
    }
    if let Ok(b) = tools::run(app, &Call::new("agenda", json!({ "periode": "aujourdhui" }))).await {
        said.push(b.headline.clone());
        if !b.lines.is_empty() {
            blocks.push(b);
        }
    }
    if config(&db).mails {
        // Gmail en panne ou lent : le point du matin se fait sans lui.
        match tokio::time::timeout(Duration::from_secs(12), mails::news()).await {
            Ok(Ok(Some(n))) if n.count > 0 => {
                let (text, block) = mails::told(&n);
                // Les noms et les objets restent écrits : seul le nombre est dit, sauf accord dans les réglages.
                if documents::config(&db).aloud {
                    aloud = Some((said.len(), mails::read_out(&n)));
                }
                said.push(text);
                blocks.extend(block);
            }
            Ok(Err(e)) => log::warn!("mails : {e}"),
            _ => {}
        }
    }
    let day = super::WEEK[now.weekday().num_days_from_monday() as usize];
    if let Some(h) = habits_of(&memory::list(&db).unwrap_or_default(), day).first() {
        said.push(format!("Et on est {day} : « {h} »."));
    }
    if let Some(s) = system::latest(app) {
        let b = tools::computer(&s);
        said.push(match b.alerts.first() {
            Some(a) => a.clone(),
            None => phrases::pick(&["Côté PC, rien à signaler.", "Le PC va bien.", "Et le PC est en forme."]).into(),
        });
        blocks.push(b);
    }
    let text = said.join(" ");
    let aloud = aloud.map(|(i, t)| {
        said[i] = t;
        said.join(" ")
    });
    Notice { kind: "matin", text, blocks, aloud }
}

// ---------------- Alertes ----------------

/// Disques presque pleins : moins de 8 %, et moins de 40 Go.
fn full_disks(s: &system::Snapshot) -> Vec<(String, u64)> {
    s.disks
        .iter()
        .filter(|d| !d.removable && d.total > 20_000_000_000 && d.available < 40_000_000_000 && (d.available as f64) < d.total as f64 * 0.08)
        .map(|d| (d.mount.trim_end_matches(['\\', ':']).to_string(), d.available))
        .collect()
}

fn hottest(s: &system::Snapshot) -> Option<f32> {
    s.gpus.iter().filter_map(|g| g.temperature_c).max_by(f32::total_cmp)
}

fn disk_notice(name: &str, left: u64) -> Notice {
    let text = phrases::pick(&["Le disque {} est presque plein : il reste {n}.", "Il ne reste que {n} sur le disque {}.", "Attention, le disque {} se remplit : plus que {n}."]).replace("{n}", &gigabytes(left)).replace("{}", name);
    Notice { kind: "disque", text, ..Default::default() }
}

fn heat_notice(degrees: f64, game: Option<&str>) -> Notice {
    let d = format!("{degrees:.0}\u{a0}°C");
    let text = match game {
        Some(g) => format!("Pendant {g}, la carte graphique est montée à {d}. Un coup d'œil aux ventilateurs ne ferait pas de mal."),
        None => format!("Attention, la carte graphique est à {d} depuis quelques minutes, sans jeu ouvert."),
    };
    Notice { kind: "chaleur", text, ..Default::default() }
}

// ---------------- Boucle ----------------

/// Peut-on parler maintenant ? Quelqu'un est là, et ne fait rien d'autre à cet instant.
fn is_free(app: &AppHandle) -> bool {
    // Jamais au milieu d'une phrase ou d'un geste : il attend une petite pause.
    is_calm(app) && (0..40).any(|_| {
        let still = desktop::idle() >= Duration::from_millis(1500);
        if !still {
            std::thread::sleep(Duration::from_millis(500));
        }
        still
    }) && is_calm(app)
}

/// Ni jeu, ni plein écran, ni conversation, ni ordre en cours.
fn is_calm(app: &AppHandle) -> bool {
    if games::is_playing(app) || games::active(app).is_some() || desktop::fullscreen_foreground().is_some() || window::is_open(app) || super::voice::in_conversation(app) || super::is_working(app) {
        return false;
    }
    if desktop::idle() > Duration::from_secs(120) {
        return false;
    }
    // Un jeu en fenêtre n'est pas en plein écran, mais c'est un jeu.
    !pc::running().first().is_some_and(|r| pc::is_game(app, r))
}

pub fn start(app: &AppHandle) {
    let app = app.clone();
    std::thread::Builder::new()
        .name("pulse-initiatives".into())
        .spawn(move || {
            // Le temps que la session s'installe.
            std::thread::sleep(Duration::from_secs(if cfg!(feature = "essai") { 5 } else { 45 }));
            let mut hot = 0u32;
            loop {
                if let Err(e) = look(&app, &mut hot) {
                    log::warn!("initiatives : {e}");
                }
                std::thread::sleep(if cfg!(feature = "essai") { Duration::from_secs(3) } else { EVERY });
            }
        })
        .ok();
}

fn look(app: &AppHandle, hot: &mut u32) -> AppResult<()> {
    let db = app.state::<Db>();
    let c = config(&db);
    if !c.enabled || !super::config(&db).enabled {
        *hot = 0;
        return Ok(());
    }
    let now = Local::now();
    let today = now.date_naive();
    let mut p = past(&db);
    let snap = system::latest(app);
    let burning = games::active(app).is_none() && snap.as_ref().and_then(hottest).is_some_and(|t| t >= HOT);
    *hot = if burning { *hot + 1 } else { 0 };

    let notice = if c.morning && is_morning(now, p.morning) {
        if !is_free(app) {
            return Ok(());
        }
        p.morning = Some(today);
        Some(tauri::async_runtime::block_on(morning(app)))
    } else if c.heat && *hot >= HOT_FOR && p.may("chaleur", today, HEAT_AGAIN) && is_free(app) {
        p.said.insert("chaleur".into(), today);
        snap.as_ref().and_then(hottest).map(|t| heat_notice(t as f64, None))
    } else if c.disk {
        // Le même disque n'est signalé que de temps en temps.
        let full = snap.as_ref().map(full_disks).unwrap_or_default().into_iter().find(|(d, _)| p.may(&format!("disque {d}"), today, DISK_AGAIN));
        match full {
            Some((d, left)) if is_free(app) => {
                p.said.insert(format!("disque {d}"), today);
                Some(disk_notice(&d, left))
            }
            _ => None,
        }
    } else {
        None
    };
    if let Some(n) = notice {
        settings::set_raw(&db, PAST, &serde_json::to_value(&p)?)?;
        tell(app, n);
    }
    Ok(())
}

/// Une partie vient de finir : si la carte graphique a vraiment trop chauffé, il le dit une fois.
pub fn after_game(app: &AppHandle, name: &str, max: Option<f64>) {
    let db = app.state::<Db>();
    let c = config(&db);
    let Some(t) = max.filter(|t| c.enabled && c.heat && *t >= HOT_IN_GAME) else { return };
    let mut p = past(&db);
    let today = Local::now().date_naive();
    if !p.may("chaleur", today, HEAT_AGAIN) {
        return;
    }
    p.said.insert("chaleur".into(), today);
    let _ = settings::set_raw(&db, PAST, &json!(p));
    let (app, name) = (app.clone(), name.to_string());
    // Le bureau revient d'abord.
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(6));
        if is_free(&app) {
            tell(&app, heat_notice(t, Some(&name)));
        }
    });
}

/// Montre le mot de Jarvis, sans prendre la main ni charger son IA.
fn tell(app: &AppHandle, n: Notice) {
    *app.state::<JarvisState>().notice.lock() = Some(n);
    window::notice(app);
}

/// Mot à afficher ; une seule fois.
#[tauri::command]
pub fn jarvis_notice(state: State<'_, JarvisState>) -> Option<Notice> {
    state.notice.lock().take()
}

#[tauri::command]
pub fn initiatives_config(db: State<'_, Db>) -> Config {
    config(&db)
}

#[tauri::command]
pub fn initiatives_configure(app: AppHandle, db: State<'_, Db>, value: Config) -> AppResult<()> {
    settings::set_raw(&db, CONFIG, &serde_json::to_value(value)?)?;
    let _ = app.emit("jarvis://changed", "initiatives");
    Ok(())
}

/// Le point du matin, tout de suite, pour l'essayer.
#[tauri::command]
pub async fn initiatives_try(app: AppHandle) -> AppResult<Value> {
    let n = morning(&app).await;
    tell(&app, n.clone());
    Ok(json!(n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(h: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 29, h, 15, 0).unwrap()
    }
    fn snap(free: u64, temp: Option<f32>) -> system::Snapshot {
        let mut s = system::Snapshot { ..Default::default() };
        s.disks = vec![system::DiskInfo { mount: "C:\\".into(), total: 500_000_000_000, available: free, ..Default::default() }];
        s.gpus = vec![system::GpuInfo { temperature_c: temp, ..Default::default() }];
        s
    }

    #[test]
    fn greets_once_each_morning() {
        let today = at(8).date_naive();
        assert!(is_morning(at(8), None) && is_morning(at(8), today.pred_opt()));
        assert!(!is_morning(at(8), Some(today)) && !is_morning(at(3), None) && !is_morning(at(14), None));
    }

    #[test]
    fn warns_without_insisting() {
        assert_eq!(full_disks(&snap(20_000_000_000, None)), [("C".to_string(), 20_000_000_000)]);
        assert!(full_disks(&snap(120_000_000_000, None)).is_empty());
        let n = disk_notice("C", 20_000_000_000);
        assert!(n.text.contains(&gigabytes(20_000_000_000)) && n.text.contains("disque C") && !n.text.contains('{'), "{}", n.text);
        assert_eq!(hottest(&snap(0, Some(88.0))), Some(88.0));
        assert!(heat_notice(92.4, Some("Rocket League")).text.contains("92\u{a0}°C"));
        let mut p = Past::default();
        let d = at(8).date_naive();
        assert!(p.may("disque C", d, DISK_AGAIN));
        p.said.insert("disque C".into(), d);
        assert!(!p.may("disque C", d + chrono::Duration::days(2), DISK_AGAIN) && p.may("disque C", d + chrono::Duration::days(4), DISK_AGAIN));
    }

    #[test]
    fn recalls_the_habits_of_the_day() {
        let f = |kind: &str, text: &str| memory::Fact { id: 1, kind: kind.into(), text: text.into(), source: "entendu".into(), at: 0 };
        let list = [f("habitude", "Tous les mardis, je vais à la salle"), f("gout", "J'aime les mardis"), f("habitude", "Le samedi je dors")];
        assert_eq!(habits_of(&list, "mardi"), ["Tous les mardis, je vais à la salle"]);
        assert!(habits_of(&list, "jeudi").is_empty());
    }
}
