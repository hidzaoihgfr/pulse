//! Les modes : une suite d'ordres sous un seul nom (« mode jeu »). Chaque ligne est une phrase que
//! Jarvis comprend ; tout se défait d'un mot (« quitte le mode jeu »).
use super::command::{self, Request};
use super::orders::Discord;
use crate::{
    db::Db,
    error::{AppError, AppResult},
    finance::norm,
    settings,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State};

const KEY: &str = "jarvis.modes";
const MOST_STEPS: usize = 12;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Mode {
    pub name: String,
    pub steps: Vec<String>,
    /// Se lance tout seul quand une partie commence, et se défait quand elle finit.
    pub with_games: bool,
}

fn first_ones() -> Vec<Mode> {
    let m = |name: &str, steps: &[&str]| Mode { name: name.into(), steps: steps.iter().map(|s| s.to_string()).collect(), with_games: false };
    vec![
        m("Jeu", &["Coupe les notifications", "Lance la musique", "Mets le volume de la musique à 30 %", "Mets le fond d'écran Verre liquide"]),
        m("Cinéma", &["Mets la musique en pause", "Range toutes les fenêtres", "Mets le fond d'écran Soie noire", "Mets le volume du PC à 60 %"]),
        m("Travail", &["Lance la musique", "Mets le volume de la musique à 20 %", "Mets le fond d'écran Aurore"]),
    ]
}

pub fn list(db: &Db) -> Vec<Mode> {
    settings::get_raw(db, KEY).ok().flatten().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_else(first_ones)
}

fn store(app: &AppHandle, list: &[Mode]) -> AppResult<()> {
    settings::set_raw(&app.state::<Db>(), KEY, &json!(list))?;
    let _ = app.emit("jarvis://changed", "modes");
    Ok(())
}

pub fn find(db: &Db, name: &str) -> Option<Mode> {
    let n = norm(name);
    let all = list(db);
    all.iter().find(|m| norm(&m.name) == n).or_else(|| all.iter().find(|m| crate::launcher::score(&m.name, name) > 0.7)).cloned()
}

/// Ce qui peut se faire sans demander : jamais une suppression, une dépense, un message ou un bouton.
fn is_safe(r: &Request) -> bool {
    match r {
        Request::Media(_) | Request::Setting { .. } | Request::Page(_) | Request::Open { .. } | Request::Window { .. } | Request::Desktop(_) | Request::Level { .. } | Request::Glass(_) | Request::Echo(_) | Request::Alerts(_) => true,
        Request::Discord(d) => !matches!(d, Discord::Write { .. } | Discord::Call(_)),
        _ => false,
    }
}

/// Les ordres d'une ligne, ou la raison pour laquelle elle ne convient pas.
pub fn read(step: &str) -> Result<Vec<Request>, &'static str> {
    let r = command::parse(step, chrono::Local::now().date_naive());
    match () {
        _ if r.is_empty() => Err("Jarvis ne comprend pas cette ligne."),
        _ if !r.iter().all(is_safe) => Err("Cette action demande votre accord à chaque fois : pas dans un mode."),
        _ => Ok(r),
    }
}

pub fn save(app: &AppHandle, mode: Mode, old: Option<&str>) -> AppResult<()> {
    let name = super::tools::capital(mode.name.trim());
    let steps: Vec<String> = mode.steps.iter().map(|s| super::tools::capital(s.trim())).filter(|s| !s.is_empty()).collect();
    if name.is_empty() || name.chars().count() > 30 {
        return Err(AppError::msg("Donnez un nom court à ce mode."));
    }
    if steps.is_empty() || steps.len() > MOST_STEPS {
        return Err(AppError::msg("Il faut entre une et douze actions."));
    }
    if let Some((s, why)) = steps.iter().find_map(|s| read(s).err().map(|e| (s, e))) {
        return Err(AppError::msg(format!("« {s} » : {why}")));
    }
    let mut all = list(&app.state::<Db>());
    let mode = Mode { name, steps, with_games: mode.with_games };
    if mode.with_games {
        // Un seul mode suit les parties.
        all.iter_mut().for_each(|m| m.with_games = false);
    }
    let key = norm(old.unwrap_or(&mode.name));
    all.retain(|m| norm(&m.name) != norm(&mode.name) || norm(&m.name) == key);
    match all.iter_mut().find(|m| norm(&m.name) == key) {
        Some(m) => *m = mode,
        None => all.push(mode),
    }
    store(app, &all)
}

#[tauri::command]
pub fn modes_list(db: State<'_, Db>, state: State<'_, super::JarvisState>) -> Value {
    json!({ "modes": list(&db), "on": state.mode.lock().as_ref().map(|m| m.0.clone()) })
}

/// Pour chaque ligne : `null` si Jarvis la comprend, sinon pourquoi non.
#[tauri::command]
pub fn modes_check(steps: Vec<String>) -> Vec<Option<&'static str>> {
    steps.iter().map(|s| if s.trim().is_empty() { None } else { read(s).err() }).collect()
}

#[tauri::command]
pub fn modes_save(app: AppHandle, mode: Mode, old: Option<String>) -> AppResult<()> {
    save(&app, mode, old.as_deref())
}

#[tauri::command]
pub fn modes_delete(app: AppHandle, name: String) -> AppResult<()> {
    let mut all = list(&app.state::<Db>());
    all.retain(|m| norm(&m.name) != norm(&name));
    store(&app, &all)
}

#[tauri::command]
pub async fn modes_run(app: AppHandle, name: String, on: bool) -> AppResult<String> {
    tauri::async_runtime::spawn_blocking(move || super::actions::mode(&app, &name, on)).await.map_err(|e| AppError::msg(e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_made_modes_are_understood() {
        for m in first_ones() {
            for s in &m.steps {
                assert!(read(s).is_ok(), "{} : {s} : {:?}", m.name, command::parse(s, chrono::Local::now().date_naive()));
            }
        }
    }

    #[test]
    fn refuses_what_needs_an_agreement() {
        for s in ["Supprime la dépense Sushi", "Ajoute une dépense de 25 €", "Envoie à Sam : j'arrive", "Écris à Tom sur Discord : salut", "Clique sur Payer", "Tartiflette"] {
            assert!(read(s).is_err(), "{s}");
        }
        for s in ["Ouvre Discord", "Coupe le son de Chrome", "Rejoins le vocal Général", "Passe en mode sombre"] {
            assert!(read(s).is_ok(), "{s}");
        }
    }
}
