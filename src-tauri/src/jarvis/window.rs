//! La barre de Jarvis : une petite fenêtre au-dessus des autres, ouverte par un raccourci
//! clavier même quand Pulse est caché.
use crate::error::{AppError, AppResult};
use crate::games;
use parking_lot::Mutex;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Shortcut, ShortcutState};

pub const LABEL: &str = "jarvis";
const WIDTH: f64 = 720.0;
const MIN_HEIGHT: f64 = 104.0;
const MAX_HEIGHT: f64 = 680.0;
/// Pendant un appel, la barre rangée devient une pastille : un micro ouvert doit toujours se voir.
const PILL: LogicalSize<f64> = LogicalSize { width: 404.0, height: 78.0 };

/// Milieu du bord haut de la barre, une fois rangée en pastille. L'utilisateur peut la déplacer.
static ANCHOR: Mutex<Option<(i32, i32)>> = Mutex::new(None);
static TUCKED: AtomicBool = AtomicBool::new(false);

pub fn is_open(app: &AppHandle) -> bool {
    app.get_webview_window(LABEL).and_then(|w| w.is_visible().ok()).unwrap_or(false)
}

/// La barre est-elle la fenêtre active ? (Le focus peut être sur la page qu'elle contient.)
fn is_active(w: &WebviewWindow) -> bool {
    #[cfg(windows)]
    return w.hwnd().map(|h| crate::desktop::is_foreground(h.0 as isize)).unwrap_or(false);
    #[cfg(not(windows))]
    w.is_focused().unwrap_or(false)
}

/// `focused` : la barre naît pour qu'on y écrive. Sinon, elle ne prend pas le clavier, même un instant.
fn create(app: &AppHandle, focused: bool) -> tauri::Result<WebviewWindow> {
    WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("jarvis.html".into()))
        .title("Jarvis")
        .inner_size(WIDTH, MIN_HEIGHT)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(false)
        .focused(focused)
        .build()
}

/// En haut de l'écran où se trouve la souris, centrée.
fn place(app: &AppHandle, w: &WebviewWindow) {
    let monitor = app.cursor_position().ok().and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten()).or_else(|| w.primary_monitor().ok().flatten());
    if let Some(m) = monitor {
        let (pos, size) = (m.position(), m.size());
        let width = WIDTH * m.scale_factor();
        let _ = w.set_position(PhysicalPosition::new(pos.x + ((size.width as f64 - width) / 2.0) as i32, pos.y + (size.height as f64 * 0.16) as i32));
    }
}

pub fn open(app: &AppHandle) {
    show(app, true);
}

/// Pour une question à la voix : la barre s'affiche sans prendre la main.
pub fn open_quiet(app: &AppHandle) {
    show(app, false);
}

fn show(app: &AppHandle, focus: bool) {
    let app = app.clone();
    // Hors du fil principal : Windows bloque la création d'une fenêtre depuis un raccourci.
    tauri::async_runtime::spawn(async move {
        let w = match app.get_webview_window(LABEL) {
            Some(w) => w,
            None => match create(&app, focus) {
                Ok(w) => w,
                Err(e) => return log::warn!("barre Jarvis : {e}"),
            },
        };
        if !w.is_visible().unwrap_or(false) && ANCHOR.lock().is_none() {
            place(&app, &w);
        }
        if focus {
            WANTED.store(true, Ordering::Relaxed);
            HELD.store(true, Ordering::Relaxed);
            let _ = w.show();
            let _ = w.set_focus();
        } else {
            reveal(&w);
        }
        let fresh = super::on_open(&app);
        let _ = app.emit_to(LABEL, "jarvis://opened", json!({ "fresh": fresh, "voice": !focus }));
    });
}

/// Un mot de Jarvis lui-même : la barre s'affiche sans prendre la main, et sans réveiller son IA.
pub fn notice(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let w = match app.get_webview_window(LABEL) {
            Some(w) => w,
            None => match create(&app, false) {
                Ok(w) => w,
                Err(e) => return log::warn!("barre Jarvis : {e}"),
            },
        };
        if !w.is_visible().unwrap_or(false) && ANCHOR.lock().is_none() {
            place(&app, &w);
        }
        reveal(&w);
        let _ = app.emit_to(LABEL, "jarvis://notice", ());
    });
}

#[track_caller]
fn conceal(w: &WebviewWindow) {
    #[cfg(feature = "essai")]
    eprintln!("BARRE : cachée depuis {}", std::panic::Location::caller());
    WANTED.store(false, Ordering::Relaxed);
    let _ = w.hide();
    // Affichée sans la main, la fenêtre échappe au suivi de Tauri : on la cache aussi directement.
    #[cfg(windows)]
    if let Ok(h) = w.hwnd() {
        crate::desktop::hide_window(h.0 as isize);
    }
}

pub fn hide(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(LABEL) {
        conceal(&w);
    }
    super::on_hide(app);
}

pub fn toggle(app: &AppHandle) {
    let active = app.get_webview_window(LABEL).map(|w| is_active(&w)).unwrap_or(false);
    if is_open(app) && active { tuck(app) } else { open(app) }
}

/// Range la barre. Pendant un appel, elle se réduit en pastille ; en partie, rien ne reste par-dessus le jeu.
pub fn tuck(app: &AppHandle) {
    if !super::voice::in_call(app) || games::is_playing(app) {
        return hide(app);
    }
    let Some(w) = app.get_webview_window(LABEL) else { return };
    let mut anchor = ANCHOR.lock();
    if anchor.is_none() {
        // En haut de l'écran, au milieu.
        *anchor = w.current_monitor().ok().flatten().map(|m| (m.position().x + m.size().width as i32 / 2, m.position().y + (6.0 * m.scale_factor()) as i32));
    }
    drop(anchor);
    // Cachée un instant, elle rend la main à la fenêtre d'avant. La barre se redessine, puis demande sa nouvelle taille.
    if is_active(&w) {
        conceal(&w);
    }
    let _ = app.emit_to(LABEL, "jarvis://tuck", ());
}

/// Plus rien de nouveau : la barre se range d'elle-même, sauf si on est en train de s'en servir.
pub fn rest(app: &AppHandle) {
    if STAYING.load(Ordering::Relaxed) {
        return;
    }
    if app.get_webview_window(LABEL).map(|w| !is_active(&w)).unwrap_or(false) && is_open(app) {
        tuck(app);
    }
}

/// La barre a-t-elle eu la main ? Montrée sans la prendre, elle signale parfois qu'elle la perd, au premier clic ailleurs.
static HELD: AtomicBool = AtomicBool::new(false);

/// La barre vient de passer devant.
pub fn on_focus(app: &AppHandle) {
    if app.get_webview_window(LABEL).map(|w| is_active(&w)).unwrap_or(false) {
        HELD.store(true, Ordering::Relaxed);
    }
}

/// La barre doit-elle être à l'écran ? Une fenêtre toute neuve se recache en finissant de naître.
static WANTED: AtomicBool = AtomicBool::new(false);

/// Affiche la barre au premier plan, sans lui donner la main.
fn reveal(w: &WebviewWindow) {
    HELD.store(false, Ordering::Relaxed);
    WANTED.store(true, Ordering::Relaxed);
    #[cfg(feature = "essai")]
    eprintln!("BARRE : montrée");
    #[cfg(windows)]
    if let Ok(h) = w.hwnd() {
        crate::desktop::show_inactive(h.0 as isize);
    }
    #[cfg(not(windows))]
    {
        let _ = w.show();
        let _ = w.set_always_on_top(true);
    }
}

/// Barre écartée le temps d'un geste.
static AWAY: AtomicBool = AtomicBool::new(false);

/// Écarte la barre pendant que Jarvis agit dans une autre application : posée par-dessus, c'est elle qui recevrait
/// ses clics. Elle revient ensuite, sans prendre la main, sauf si on l'a fermée entre-temps.
pub struct Aside(Option<WebviewWindow>);

pub fn aside(app: &AppHandle) -> Aside {
    // Active, on est en train d'y écrire : elle reste.
    let w = app.get_webview_window(LABEL).filter(|w| w.is_visible().unwrap_or(false) && !is_active(w));
    if let Some(w) = &w {
        AWAY.store(true, Ordering::Relaxed);
        WANTED.store(true, Ordering::Relaxed);
        #[cfg(windows)]
        if let Ok(h) = w.hwnd() {
            crate::desktop::hide_window(h.0 as isize);
        }
        #[cfg(not(windows))]
        let _ = w.hide();
    }
    Aside(w)
}

impl Drop for Aside {
    fn drop(&mut self) {
        if let Some(w) = self.0.take() {
            AWAY.store(false, Ordering::Relaxed);
            if WANTED.load(Ordering::Relaxed) {
                reveal(&w);
            }
        }
    }
}

/// Fin de l'appel : la prochaine ouverture reprend sa place habituelle.
pub fn undock() {
    *ANCHOR.lock() = None;
    TUCKED.store(false, Ordering::Relaxed);
}

/// Pastille déplacée à la souris.
pub fn on_moved(app: &AppHandle, x: i32, y: i32) {
    let Some(w) = app.get_webview_window(LABEL) else { return };
    let mut anchor = ANCHOR.lock();
    if TUCKED.load(Ordering::Relaxed) && anchor.is_some() && is_active(&w) {
        if let Ok(s) = w.outer_size() {
            *anchor = Some((x + s.width as i32 / 2, y));
        }
    }
}

/// Donne sa taille à la barre. Une fois rangée en pastille, elle s'agrandit et se réduit sur place, sans sortir de l'écran.
fn fit(w: &WebviewWindow, size: LogicalSize<f64>) {
    let anchor = *ANCHOR.lock();
    if let (Some((x, y)), Ok(Some(m))) = (anchor, w.current_monitor()) {
        let s = size.to_physical::<i32>(m.scale_factor());
        let (left, top) = (m.position().x, m.position().y);
        let (right, bottom) = (left + m.size().width as i32, top + m.size().height as i32);
        let _ = w.set_position(PhysicalPosition::new((x - s.width / 2).min(right - s.width).max(left), y.min(bottom - s.height).max(top)));
    }
    let _ = w.set_size(size);
}

/// Une boîte de dialogue est ouverte : la barre l'attend.
static STAYING: AtomicBool = AtomicBool::new(false);

pub struct Stay;

pub fn stay() -> Stay {
    STAYING.store(true, Ordering::Relaxed);
    Stay
}

impl Drop for Stay {
    fn drop(&mut self) {
        STAYING.store(false, Ordering::Relaxed);
    }
}

/// Un fichier passe au-dessus de la barre, ou vient d'y être posé.
pub fn on_drag(app: &AppHandle, e: &tauri::DragDropEvent) {
    use tauri::DragDropEvent::*;
    match e {
        Enter { .. } => {
            let _ = app.emit_to(LABEL, "jarvis://drag", true);
        }
        Drop { paths, .. } => {
            let _ = app.emit_to(LABEL, "jarvis://drag", false);
            if let Some(p) = paths.first() {
                super::documents::take(app, p.clone());
                open(app);
            }
        }
        Leave => {
            let _ = app.emit_to(LABEL, "jarvis://drag", false);
        }
        _ => {}
    }
}

/// Clic ailleurs : on range la barre, sauf si le focus n'a fait que changer à l'intérieur.
pub fn on_blur(app: &AppHandle) {
    // Un mot de Jarvis ou une réponse à la voix restent le temps d'être lus : c'est la barre qui les retire.
    if !HELD.swap(false, Ordering::Relaxed) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        // Bouton encore enfoncé : un fichier est peut-être en route vers la barre.
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        if crate::desktop::is_mouse_down() {
            while crate::desktop::is_mouse_down() && std::time::Instant::now() < end {
                tokio::time::sleep(std::time::Duration::from_millis(40)).await;
            }
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        }
        rest(&app);
    });
}

pub fn resize(app: &AppHandle, height: f64, pill: bool) {
    if let Some(w) = app.get_webview_window(LABEL) {
        TUCKED.store(pill, Ordering::Relaxed);
        fit(&w, if pill { PILL } else { LogicalSize::new(WIDTH, height.clamp(MIN_HEIGHT, MAX_HEIGHT)) });
        let hidden = !w.is_visible().unwrap_or(true);
        if hidden && !AWAY.load(Ordering::Relaxed) && ((pill && super::voice::in_call(app) && !games::is_playing(app)) || WANTED.load(Ordering::Relaxed)) {
            reveal(&w);
        }
    }
}

const ESCAPE: &str = "Escape";

/// Pendant que Jarvis parle, Échap le fait taire partout ; sauf en partie, où il sert au jeu.
pub fn grab_escape(app: &AppHandle) {
    if !crate::games::is_playing(app) {
        let _ = app.global_shortcut().register(ESCAPE);
    }
}

pub fn release_escape(app: &AppHandle) {
    let keys = app.global_shortcut();
    if keys.is_registered(ESCAPE) {
        let _ = keys.unregister(ESCAPE);
    }
}

/// Raccourcis globaux : celui de Jarvis (appui court ou maintenu), et Échap quand il parle.
/// Le système appelle cette fonction depuis le fil qui gère les raccourcis : y poser ou retirer un
/// raccourci le bloquerait sur lui-même. Tout est donc traité ailleurs, dans l'ordre.
pub fn on_shortcut(app: &AppHandle, s: &Shortcut, state: ShortcutState) {
    app.state::<super::voice::VoiceState>().key(super::voice::Key {
        escape: s.key == Code::Escape && s.mods.is_empty(),
        pressed: state == ShortcutState::Pressed,
    });
}

/// Remplace le raccourci actif. En cas d'échec, l'ancien est remis.
pub fn set_shortcut(app: &AppHandle, old: Option<&str>, new: Option<&str>) -> AppResult<()> {
    let keys = app.global_shortcut();
    if let Some(o) = old {
        let _ = keys.unregister(o);
    }
    let Some(n) = new else { return Ok(()) };
    keys.register(n).map_err(|e| {
        if let Some(o) = old {
            let _ = keys.register(o);
        }
        log::warn!("raccourci {n} : {e}");
        AppError::msg(format!("Le raccourci {n} est déjà utilisé par une autre application, ou n'est pas valide."))
    })
}
