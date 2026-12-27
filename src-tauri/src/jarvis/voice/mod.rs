//! La voix de Jarvis : maintenir le raccourci pour parler, relâcher pour envoyer.
//!
//! L'écoute se passe sur ce PC, sur le processeur. Le son du micro vit en mémoire le temps d'être
//! compris, puis il est effacé ; rien n'est écrit sur le disque. La réponse est dite par ElevenLabs. La question comprise suit le même
//! chemin qu'une question tapée : la barre l'affiche et appelle `jarvis_ask`.
mod audio;
mod call;
mod eleven;
mod engine;
pub(crate) mod heard;
mod models;
mod spoken;
mod tone;
mod wake;

pub use heard::distance;

use super::{phrases, window};
use crate::{
    db::Db,
    error::{AppError, AppResult},
    games, media, settings,
};
use audio::{Player, Recorder, Sound};
use eleven::{Render, Service, Style};
use engine::Ears;
use models::EARS;
use parking_lot::{Condvar, Mutex};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

const CONFIG: &str = "jarvis.voice";
/// En dessous, c'est un appui court : la barre s'ouvre sans écouter.
const HOLD: Duration = Duration::from_millis(220);
/// Les modèles occupent près d'un gigaoctet de mémoire : on les libère après ce délai.
const UNLOAD_AFTER: Duration = Duration::from_secs(5 * 60);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub enabled: bool,
    /// Écouter « OK Jarvis » en continu. Désactivé par défaut : le micro reste alors ouvert.
    pub wake: bool,
    /// Y compris pendant une partie.
    pub wake_in_game: bool,
    /// Identifiant du micro ; vide : celui de Windows.
    pub mic: String,
    /// Répondre à voix haute aux questions posées à la voix.
    pub reply: bool,
    /// Voix ElevenLabs : identifiant, et nom affiché.
    #[serde(alias = "onlineVoice")]
    pub voice_id: String,
    pub voice_name: String,
    /// Rendu : « live » (expressif et immédiat), « studio » (le plus beau, plus lent) ou « flash » (sans expressions).
    pub render: String,
    /// Réglage d'avant la 2.0 : « rapide » plutôt que « naturel ».
    #[serde(skip_serializing)]
    pub fast: bool,
    /// Respirations, pauses et ton selon le propos (sauf « flash »).
    pub expressive: bool,
    /// Le couper en parlant, et enchaîner sans redire « OK Jarvis ». Le micro s'ouvre le temps de sa réponse.
    pub interrupt: bool,
    pub speed: f32,
    pub volume: f32,
    /// Baisser la musique pendant l'écoute et la réponse.
    pub duck: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config { enabled: true, wake: false, wake_in_game: true, mic: String::new(), reply: true, voice_id: String::new(), voice_name: String::new(), render: String::new(), fast: false, expressive: true, interrupt: true, speed: 1.0, volume: 0.9, duck: true }
    }
}

impl Config {
    fn checked(mut self) -> Self {
        self.voice_id = eleven::voice_id(&self.voice_id).unwrap_or_default();
        if Render::named(&self.render).is_none() {
            self.render = if self.fast { "flash" } else { "live" }.into();
        }
        self.speed = self.speed.clamp(0.7, 1.2);
        self.volume = self.volume.clamp(0.0, 1.0);
        self
    }
}

impl Config {
    fn style(&self) -> Style {
        Style { render: Render::named(&self.render).unwrap_or_default(), speed: self.speed }
    }
}

/// Touche d'un raccourci global.
pub struct Key {
    pub escape: bool,
    pub pressed: bool,
}

/// Appel en cours, tel que la barre l'affiche.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CallState {
    /// Début, en millisecondes.
    since: i64,
    /// Le micro est ouvert et tout est prêt.
    live: bool,
    muted: bool,
    /// Jarvis répond « Je vous écoute. » en décrochant.
    #[serde(skip)]
    greet: bool,
}

/// Question comprise, à prendre par la barre.
#[derive(Serialize, Clone, Debug)]
pub struct Heard {
    text: String,
    /// Dite dans la foulée de la précédente, avant toute réponse : elle la complète sans doute.
    follows: bool,
}

/// Ce que Jarvis a dit, et quand : de quoi reconnaître sa voix si le micro l'entend.
struct Spoken {
    /// Il s'allonge pendant que la réponse s'écrit.
    text: Arc<Mutex<String>>,
    from: Instant,
    to: Option<Instant>,
}

pub struct VoiceState {
    keys: Mutex<Option<Sender<Key>>>,
    ears: Mutex<Option<Arc<Ears>>>,
    /// Petites phrases déjà dites (« C'est noté. ») : rejouées sans dépenser de crédits.
    said: Mutex<Vec<(String, Arc<Sound>)>>,
    /// Façon de dire la prochaine réponse.
    take: AtomicU64,
    used: Mutex<Instant>,
    recorder: Mutex<Option<Recorder>>,
    /// Numéro de l'appui en cours : un relâchement ou un nouvel appui l'invalide.
    press: AtomicU64,
    down: AtomicBool,
    /// L'appui a duré assez longtemps pour devenir une écoute.
    held: AtomicBool,
    /// Appui qui n'a servi qu'à couper la voix.
    muted_only: AtomicBool,
    /// Dernière question comprise, en attente d'être prise par la barre.
    question: Mutex<Option<Heard>>,
    player: Mutex<Option<Player>>,
    /// Numéro de la lecture en cours.
    speech: AtomicU64,
    installing: AtomicBool,
    /// Échap pendant la réflexion : la réponse à venir s'affichera sans être lue.
    quiet: AtomicBool,
    /// Réglages modifiés : l'écoute continue redémarre avec les nouveaux.
    changes: AtomicU64,
    /// Essai du micro en cours : l'écoute continue se met en retrait.
    testing: AtomicBool,
    /// Question en cours après « OK Jarvis », et demande de l'abandonner.
    waking: AtomicBool,
    dismiss: AtomicBool,
    /// État de l'écoute continue : active, ou raison de l'arrêt.
    wake_on: AtomicBool,
    wake_error: Mutex<Option<String>>,
    /// Appel en cours. `None` : raccroché.
    call: Mutex<Option<CallState>>,
    /// Quelqu'un parle pendant l'appel : la réponse attend son tour.
    talking: AtomicBool,
    spoken: Mutex<VecDeque<Spoken>>,
    /// Hors appel, le micro reste ouvert le temps d'une réponse, et un peu après.
    follow: AtomicBool,
    /// Réponses en préparation.
    busy: AtomicU32,
    /// Niveau de la dernière question.
    level: Mutex<f32>,
    /// Ce que l'écoute a appris de la pièce, avec ce micro.
    room: Mutex<(String, call::Room)>,
    /// Dernier usage de la connexion à ElevenLabs.
    linked: Mutex<Option<Instant>>,
    /// Fin de la dernière question, pour mesurer l'attente pendant les essais.
    #[cfg(feature = "essai")]
    asked: Mutex<Option<Instant>>,
    /// Dernière fois qu'il a dit ne pas avoir compris, en conversation.
    lost: Mutex<Option<Instant>>,
    /// Réveille le fil d'écoute quand un appel commence.
    bell: (Mutex<()>, Condvar),
}

impl VoiceState {
    pub fn new() -> Self {
        VoiceState {
            keys: Mutex::new(None),
            ears: Mutex::new(None),
            said: Mutex::new(vec![]),
            take: AtomicU64::new(0),
            used: Mutex::new(Instant::now()),
            recorder: Mutex::new(None),
            press: AtomicU64::new(0),
            down: AtomicBool::new(false),
            held: AtomicBool::new(false),
            muted_only: AtomicBool::new(false),
            question: Mutex::new(None),
            player: Mutex::new(None),
            speech: AtomicU64::new(0),
            installing: AtomicBool::new(false),
            quiet: AtomicBool::new(false),
            changes: AtomicU64::new(0),
            testing: AtomicBool::new(false),
            waking: AtomicBool::new(false),
            dismiss: AtomicBool::new(false),
            wake_on: AtomicBool::new(false),
            wake_error: Mutex::new(None),
            call: Mutex::new(None),
            talking: AtomicBool::new(false),
            spoken: Mutex::default(),
            follow: AtomicBool::new(false),
            busy: AtomicU32::new(0),
            level: Mutex::new(0.0),
            room: Mutex::default(),
            linked: Mutex::new(None),
            #[cfg(feature = "essai")]
            asked: Mutex::new(None),
            lost: Mutex::new(None),
            bell: Default::default(),
        }
    }

    pub fn key(&self, k: Key) {
        if let Some(tx) = self.keys.lock().as_ref() {
            let _ = tx.send(k);
        }
    }
}

fn config(app: &AppHandle) -> Config {
    settings::get_raw(&app.state::<Db>(), CONFIG).ok().flatten().and_then(|v| serde_json::from_value::<Config>(v).ok()).unwrap_or_default().checked()
}

fn root(app: &AppHandle) -> AppResult<PathBuf> {
    app.path().app_local_data_dir().map(|d| d.join("voix")).map_err(|e| AppError::msg(e.to_string()))
}

fn installed(app: &AppHandle) -> bool {
    root(app).map(|r| EARS.installed(&r)).unwrap_or(false)
}

/// État affiché par la barre : listening, understanding, speaking, idle, error.
fn emit(app: &AppHandle, state: &str, detail: Value) {
    let _ = app.emit("voice://state", json!({ "state": state, "detail": detail }));
}

/// Traite les raccourcis dans l'ordre, et libère les modèles inutilisés.
pub fn start(app: &AppHandle) {
    // Messages de bienvenue de la 1.0.0 et ancienne voix locale : retirés depuis.
    if let Ok(r) = root(app) {
        for old in ["accueil", models::RETIRED] {
            let _ = std::fs::remove_dir_all(r.join(old));
        }
    }
    let (tx, rx) = channel::<Key>();
    *app.state::<VoiceState>().keys.lock() = Some(tx);
    let keys = app.clone();
    std::thread::spawn(move || {
        for k in rx {
            match k {
                Key { escape: true, pressed: true } => escape(&keys),
                Key { escape: true, .. } => {}
                Key { pressed: true, .. } => key_down(&keys),
                _ => key_up(&keys),
            }
        }
    });
    let live = app.clone();
    std::thread::Builder::new().name("pulse-wake".into()).spawn(move || wake_loop(&live)).ok();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut stocked = false;
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            // Une fois par voix : les mots qui font patienter sont alors déjà sur le disque.
            if !stocked && !games::is_playing(&app) {
                stocked = true;
                stock_up(&app);
            }
            let st = app.state::<VoiceState>();
            let busy = st.down.load(Ordering::Relaxed) || st.player.lock().is_some();
            if !busy && st.used.lock().elapsed() > UNLOAD_AFTER {
                *st.ears.lock() = None;
            }
        }
    });
}

/// Quelqu'un parle à Jarvis : la connexion à ElevenLabs s'ouvre pendant ce temps.
fn link(app: &AppHandle) {
    let c = config(app);
    {
        let st = app.state::<VoiceState>();
        let mut last = st.linked.lock();
        if !c.reply || c.voice_id.is_empty() || last.map(|t| t.elapsed() < Duration::from_secs(45)).unwrap_or(false) {
            return;
        }
        *last = Some(Instant::now());
    }
    tauri::async_runtime::spawn(async move {
        if let Ok(s) = Service::saved() {
            s.wake().await;
        }
    });
}

fn ears(app: &AppHandle) -> AppResult<Arc<Ears>> {
    let st = app.state::<VoiceState>();
    *st.used.lock() = Instant::now();
    let mut e = st.ears.lock();
    if e.is_none() {
        *e = Some(Arc::new(Ears::load(&root(app)?)?));
    }
    Ok(e.clone().unwrap())
}

/// Baisse ou remonte la musique. Pendant un appel, elle reste basse du début à la fin.
fn duck(app: &AppHandle, on: bool) {
    if if on { config(app).duck } else { !in_call(app) } {
        media::duck(app, on);
    }
}

// ---------------- « OK Jarvis » ----------------

fn wake_loop(app: &AppHandle) {
    let st = app.state::<VoiceState>();
    loop {
        if in_call(app) {
            st.follow.store(false, Ordering::Relaxed);
            let error = converse(app, Kind::Call).err().map(|e| e.to_string());
            call_ended(app, error);
            continue;
        }
        if st.follow.load(Ordering::Relaxed) {
            if let Err(e) = converse(app, Kind::Follow) {
                log::warn!("suite de la conversation : {e}");
            }
            follow_ended(app);
            continue;
        }
        let mut wait = Duration::from_millis(700);
        let c = config(app);
        if c.enabled && c.wake && installed(app) && (c.wake_in_game || !games::is_playing(app)) {
            let r = wake_session(app, &c);
            st.wake_on.store(false, Ordering::Relaxed);
            if st.waking.swap(false, Ordering::Relaxed) {
                window::release_escape(app);
                duck(app, false);
                emit(app, "idle", Value::Null);
            }
            let failed = r.err().map(|e| e.to_string());
            if let Some(e) = &failed {
                log::warn!("écoute continue : {e}");
            }
            if failed.is_some() {
                wait = Duration::from_secs(5);
            }
            *st.wake_error.lock() = failed;
        } else {
            *st.wake_error.lock() = None;
        }
        let mut g = st.bell.0.lock();
        if !in_call(app) && !st.follow.load(Ordering::Relaxed) {
            st.bell.1.wait_for(&mut g, wait);
        }
    }
}

/// Écoute jusqu'à un changement de réglage, une partie (si demandé) ou une panne du micro.
fn wake_session(app: &AppHandle, c: &Config) -> AppResult<()> {
    let st = app.state::<VoiceState>();
    let version = st.changes.load(Ordering::Relaxed);
    let ears = ears(app)?;
    let mut wake = wake::Wake::new(&root(app)?)?;
    let mut mic = Mic::open(&c.mic)?;
    st.wake_on.store(true, Ordering::Relaxed);
    *st.wake_error.lock() = None;
    let hear = |s: &[f32]| ears.hear(&Sound { samples: s.to_vec(), rate: wake::RATE });
    loop {
        std::thread::sleep(Duration::from_millis(60));
        if st.changes.load(Ordering::Relaxed) != version || st.follow.load(Ordering::Relaxed) || (!c.wake_in_game && games::is_playing(app)) {
            return Ok(());
        }
        let raw = mic.take().ok_or_else(|| AppError::msg("Le micro ne répond plus. Nouvel essai dans quelques secondes."))?;
        // Les modèles restent chargés tant que l'écoute est active.
        *st.used.lock() = Instant::now();
        // Raccourci maintenu, essai du micro, ou Jarvis qui parle : on n'écoute pas par-dessus.
        let taken = st.down.load(Ordering::Relaxed) || st.recorder.lock().is_some() || st.testing.load(Ordering::Relaxed);
        if taken || st.player.lock().is_some() || st.dismiss.load(Ordering::Relaxed) {
            st.dismiss.store(false, Ordering::Relaxed);
            wake.reset();
            if st.waking.swap(false, Ordering::Relaxed) && !taken {
                duck(app, false);
                emit(app, "idle", Value::Null);
            }
            continue;
        }
        if wake.listening() {
            emit(app, "listening", json!(audio::meter(&raw)));
        }
        for block in raw.chunks(wake::BLOCK) {
            match wake.feed(block, hear) {
                wake::Step::Nothing => {}
                wake::Step::Woke => {
                    st.quiet.store(false, Ordering::Relaxed);
                    st.waking.store(true, Ordering::Relaxed);
                    window::open_quiet(app);
                    window::grab_escape(app);
                    duck(app, true);
                    link(app);
                    emit(app, "listening", json!(0.0));
                }
                wake::Step::Question(q) => {
                    #[cfg(feature = "essai")]
                    {
                        *st.asked.lock() = Instant::now().checked_sub(wake.waited);
                    }
                    *st.level.lock() = wake.level;
                    st.waking.store(false, Ordering::Relaxed);
                    emit(app, "understanding", Value::Null);
                    let result = fix(app, &q);
                    let app = app.clone();
                    std::thread::spawn(move || deliver(&app, result));
                }
                wake::Step::GaveUp => {
                    st.waking.store(false, Ordering::Relaxed);
                    window::release_escape(app);
                    duck(app, false);
                    emit(app, "error", json!("Je n'ai pas entendu la suite."));
                }
            }
        }
    }
}

/// Micro ouvert, rendu par blocs entiers à la fréquence des modèles.
struct Mic {
    live: audio::Live,
    resampler: sherpa_onnx::LinearResampler,
    rest: Vec<f32>,
    last_sound: Instant,
}

impl Mic {
    fn open(id: &str) -> AppResult<Self> {
        let live = audio::Live::open(id)?;
        let resampler = sherpa_onnx::LinearResampler::create(live.rate as i32, wake::RATE as i32).ok_or_else(|| AppError::msg("Format de micro non pris en charge."))?;
        Ok(Mic { live, resampler, rest: vec![], last_sound: Instant::now() })
    }
    /// Son reçu depuis la dernière fois. `None` : le micro ne répond plus.
    fn take(&mut self) -> Option<Vec<f32>> {
        let raw = self.live.take();
        if !raw.is_empty() {
            self.last_sound = Instant::now();
            self.rest.extend(self.resampler.resample(&raw, false));
        }
        let ready = self.rest.len() / wake::BLOCK * wake::BLOCK;
        (!self.live.is_broken() && self.last_sound.elapsed() < Duration::from_secs(8)).then(|| self.rest.drain(..ready).collect())
    }
}

// ---------------- Appel ----------------

/// Suite d'une phrase : dite dans ce délai, et avant toute réponse.
const SAME_BREATH: Duration = Duration::from_millis(2500);
/// La voix de Jarvis s'entend encore un peu après la fin : carte son, écho de la pièce.
const TAIL: Duration = Duration::from_millis(350);

pub fn in_call(app: &AppHandle) -> bool {
    app.state::<VoiceState>().call.lock().is_some()
}

fn emit_call(app: &AppHandle, error: Option<String>) {
    let call = app.state::<VoiceState>().call.lock().clone();
    let _ = app.emit("voice://call", json!({ "call": call, "error": error }));
}

/// Décroche. `greet` : Jarvis répond « Je vous écoute. »
pub fn call_start(app: &AppHandle, greet: bool) -> AppResult<()> {
    if !config(app).enabled {
        return Err(AppError::msg("La commande vocale est désactivée. Ouvrez Paramètres, Voix dans Pulse."));
    }
    if !installed(app) {
        return Err(AppError::msg(MISSING));
    }
    let st = app.state::<VoiceState>();
    {
        let mut call = st.call.lock();
        if call.is_some() {
            return Ok(());
        }
        *call = Some(CallState { since: chrono::Utc::now().timestamp_millis(), live: false, muted: false, greet });
    }
    st.quiet.store(false, Ordering::Relaxed);
    emit_call(app, None);
    // L'écoute de « OK Jarvis » rend le micro, et l'appel le prend.
    st.changes.fetch_add(1, Ordering::Relaxed);
    ring(app);
    Ok(())
}

/// Réveille le fil d'écoute.
fn ring(app: &AppHandle) {
    let st = app.state::<VoiceState>();
    let _g = st.bell.0.lock();
    st.bell.1.notify_all();
}

/// Raccroche. Le micro se ferme aussitôt.
pub fn call_stop(app: &AppHandle) {
    if app.state::<VoiceState>().call.lock().take().is_some() {
        hush(app);
        emit_call(app, None);
    }
}

fn call_ended(app: &AppHandle, error: Option<String>) {
    let st = app.state::<VoiceState>();
    st.talking.store(false, Ordering::Relaxed);
    if let Some(e) = &error {
        log::warn!("appel : {e}");
        st.call.lock().take();
        hush(app);
        emit_call(app, error);
    }
    window::undock();
    window::release_escape(app);
    duck(app, false);
    chime(app, false);
}

/// Deux notes : on sait que l'appel commence ou finit sans regarder l'écran.
fn chime(app: &AppHandle, up: bool) {
    let volume = config(app).volume;
    std::thread::spawn(move || {
        if let Ok(p) = Player::new() {
            p.push(&audio::chime(up), volume);
            p.finish();
        }
    });
}

/// Ce que Jarvis disait à cet instant.
fn saying(st: &VoiceState, at: Instant) -> Option<String> {
    st.spoken.lock().iter().rev().find(|s| at >= s.from && s.to.map(|t| at <= t + TAIL).unwrap_or(true)).map(|s| s.text.lock().clone())
}

/// Hors appel, temps laissé après une réponse pour enchaîner.
const FOLLOW: Duration = Duration::from_secs(7);

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Du décroché au raccroché.
    Call,
    /// Le temps d'une réponse, et un peu après : on peut le couper et enchaîner.
    Follow,
}

/// Referme le micro resté ouvert après une réponse.
pub fn unfollow(app: &AppHandle) {
    app.state::<VoiceState>().follow.store(false, Ordering::Relaxed);
}

fn follow_ended(app: &AppHandle) {
    let st = app.state::<VoiceState>();
    st.follow.store(false, Ordering::Relaxed);
    st.talking.store(false, Ordering::Relaxed);
    let _ = app.emit("voice://follow", false);
    // Une nouvelle question à la touche a pu prendre la suite.
    if st.player.lock().is_none() && st.recorder.lock().is_none() && st.busy.load(Ordering::Relaxed) == 0 && !in_call(app) {
        window::release_escape(app);
        duck(app, false);
        emit(app, "idle", Value::Null);
    }
}

/// Écoute sans mot d'activation : pendant un appel, ou à la suite d'une réponse.
fn converse(app: &AppHandle, kind: Kind) -> AppResult<()> {
    let st = app.state::<VoiceState>();
    let calling = kind == Kind::Call;
    let mut c = config(app);
    let mut version = st.changes.load(Ordering::Relaxed);
    // Le micro s'ouvre en premier : rien n'est perdu pendant que les modèles se chargent.
    let mut mic = Mic::open(&c.mic)?;
    if calling {
        chime(app, true);
        duck(app, true);
        link(app);
    } else {
        let _ = app.emit("voice://follow", true);
    }
    if st.call.lock().as_ref().map(|x| x.greet).unwrap_or(false) && c.reply && !c.voice_id.is_empty() {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(e) = say(&app, phrases::LISTENING, &config(&app), false).await {
                hush(&app);
                emit(&app, "error", json!(e.to_string()));
            }
        });
    }
    let ears = ears(app)?;
    let mut call = call::Call::new(&root(app)?)?;
    if st.room.lock().0 == c.mic {
        call.enter(st.room.lock().1.clone());
    }
    if !calling {
        call.expect(*st.level.lock());
    }
    let hear = |s: &[f32]| ears.hear(&Sound { samples: s.to_vec(), rate: wake::RATE });
    if calling {
        if let Some(x) = st.call.lock().as_mut() {
            x.live = true;
        }
        emit_call(app, None);
    }
    let mut calm = Instant::now();
    let mut playing = games::is_playing(app);
    let (mut began, mut last) = (Instant::now(), None::<Instant>);
    let (mut level, mut failures) = (0.0f32, 0);
    loop {
        std::thread::sleep(Duration::from_millis(40));
        let muted = match st.call.lock().as_ref() {
            Some(x) if calling => x.muted,
            // Raccroché, ou décroché entre-temps.
            _ if calling => return Ok(()),
            Some(_) => return Ok(()),
            None => false,
        };
        if !calling {
            // Échap, la touche ou un essai du micro reprennent la main.
            if !st.follow.load(Ordering::Relaxed) || st.down.load(Ordering::Relaxed) || st.recorder.lock().is_some() || st.testing.load(Ordering::Relaxed) {
                return Ok(());
            }
            if st.player.lock().is_some() || st.busy.load(Ordering::Relaxed) > 0 || st.talking.load(Ordering::Relaxed) {
                calm = Instant::now();
            } else if calm.elapsed() > FOLLOW {
                return Ok(());
            }
        }
        if st.changes.load(Ordering::Relaxed) != version {
            version = st.changes.load(Ordering::Relaxed);
            let old = std::mem::replace(&mut c, config(app));
            if !c.enabled || !installed(app) || (!calling && !c.interrupt) {
                call_stop(app);
                return Ok(());
            }
            if c.mic != old.mic {
                call.reset();
                mic = Mic::open(&c.mic)?;
            }
        }
        // En partie, seule la voix compte : rien ne s'affiche par-dessus le jeu.
        if calling && games::is_playing(app) != playing {
            playing = !playing;
            if playing { window::hide(app) } else { window::open_quiet(app) }
        }
        *st.used.lock() = Instant::now();
        let Some(raw) = mic.take() else {
            // Casque rebranché, sortie de veille : le micro revient souvent tout de suite.
            failures += 1;
            if failures > 3 {
                return Err(AppError::msg("Le micro ne répond plus : l'appel est terminé."));
            }
            call.reset();
            std::thread::sleep(Duration::from_secs(1));
            mic = Mic::open(&c.mic)?;
            continue;
        };
        if muted || st.testing.load(Ordering::Relaxed) {
            call.reset();
            st.talking.store(false, Ordering::Relaxed);
            continue;
        }
        let heard = Instant::now();
        let mut told = false;
        for (i, block) in raw.chunks(wake::BLOCK).enumerate() {
            // Moment où ce son a été capté : le traitement peut avoir pris du retard.
            let late = Duration::from_secs_f32(raw.len().saturating_sub((i + 1) * wake::BLOCK) as f32 / wake::RATE as f32);
            let at = heard.checked_sub(late).unwrap_or(heard);
            let script = saying(&st, at);
            told |= script.is_some();
            let step = call.feed(block, call::Moment { script: script.as_deref(), asking: super::is_waiting(app) }, hear);
            #[cfg(feature = "essai")]
            if step != call::Step::Nothing {
                eprintln!("ÉCOUTE : {step:?}");
            }
            match step {
                call::Step::Nothing => {}
                call::Step::Soften | call::Step::Restore if st.player.lock().is_none() => {}
                s @ (call::Step::Soften | call::Step::Restore) => {
                    if let Some(p) = st.player.lock().as_ref() {
                        p.soften(s == call::Step::Soften);
                    }
                }
                call::Step::Talking => {
                    began = at;
                    st.talking.store(true, Ordering::Relaxed);
                    link(app);
                    if !calling {
                        duck(app, true);
                    }
                }
                call::Step::Silence => {
                    st.talking.store(false, Ordering::Relaxed);
                    if !calling && st.player.lock().is_none() && st.busy.load(Ordering::Relaxed) == 0 {
                        duck(app, false);
                    }
                }
                call::Step::Hush => {
                    hush(app);
                    st.talking.store(false, Ordering::Relaxed);
                }
                call::Step::Interrupt => {
                    began = at;
                    st.talking.store(true, Ordering::Relaxed);
                    hush(app);
                    duck(app, true);
                }
                // Hors appel, deux mots sans rapport ne lui étaient sans doute pas adressés.
                call::Step::Said(q) if !calling && !crate::jarvis::is_for_him(app, &q) => {
                    #[cfg(feature = "essai")]
                    eprintln!("ÉCOUTE : « {q} » n'était pas pour lui");
                    st.talking.store(false, Ordering::Relaxed);
                    duck(app, false);
                }
                call::Step::Said(q) => {
                    // Une réponse encore en préparation ne vaut plus : la question a continué, ou changé.
                    let answered = last.map(|l| st.spoken.lock().iter().any(|s| s.from > l)).unwrap_or(true);
                    let follows = !answered && last.map(|l| began.saturating_duration_since(l) < SAME_BREATH).unwrap_or(false);
                    #[cfg(feature = "essai")]
                    {
                        *st.asked.lock() = at.checked_sub(call.waited);
                    }
                    last = Some(at);
                    failures = 0;
                    hush(app);
                    st.talking.store(false, Ordering::Relaxed);
                    st.quiet.store(false, Ordering::Relaxed);
                    let text = fix(app, &q).unwrap_or(q);
                    mark(app, "compris");
                    *st.question.lock() = Some(Heard { text, follows });
                    emit(app, "heard", Value::Null);
                }
            }
        }
        if told {
            *st.room.lock() = (c.mic.clone(), call.room());
        }
        // Niveau du micro : inutile si personne ne le voit.
        let l = audio::meter(&raw);
        if (l - level).abs() > 0.04 && (calling || st.talking.load(Ordering::Relaxed)) && st.player.lock().is_none() && window::is_open(app) {
            level = l;
            emit(app, "listening", json!(l));
        }
    }
}

#[tauri::command]
pub fn voice_call_start(app: AppHandle) -> AppResult<()> {
    call_start(&app, true)
}

#[tauri::command]
pub fn voice_call_stop(app: AppHandle) {
    call_stop(&app);
}

#[tauri::command]
pub fn voice_call_mute(app: AppHandle, muted: bool) {
    if let Some(c) = app.state::<VoiceState>().call.lock().as_mut() {
        c.muted = muted;
    }
    emit_call(&app, None);
}

#[tauri::command]
pub fn voice_call_state(state: State<'_, VoiceState>) -> Option<CallState> {
    state.call.lock().clone()
}

// ---------------- Raccourci ----------------

const MISSING: &str = "La reconnaissance vocale n'est pas installée. Ouvrez Paramètres, Voix dans Pulse.";

/// Touche enfoncée.
fn key_down(app: &AppHandle) {
    let st = app.state::<VoiceState>();
    if st.down.swap(true, Ordering::Relaxed) {
        return;
    }
    let id = st.press.fetch_add(1, Ordering::Relaxed) + 1;
    st.held.store(false, Ordering::Relaxed);
    // Il parle : l'appui le fait taire. Le maintenir permet d'enchaîner une question.
    st.muted_only.store(hush(app), Ordering::Relaxed);
    // En appel, il écoute déjà : le raccourci ne sert qu'à montrer ou ranger la barre.
    if !config(app).enabled || in_call(app) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(HOLD).await;
        let st = app.state::<VoiceState>();
        if st.press.load(Ordering::Relaxed) != id || !st.down.load(Ordering::Relaxed) {
            return;
        }
        st.held.store(true, Ordering::Relaxed);
        st.quiet.store(false, Ordering::Relaxed);
        window::open_quiet(&app);
        if !installed(&app) {
            return emit(&app, "error", json!(MISSING));
        }
        // Le chargement commence pendant que la question se pose.
        link(&app);
        let warm = app.clone();
        std::thread::spawn(move || {
            let _ = ears(&warm);
        });
        listen(&app, id);
    });
}

fn listen(app: &AppHandle, id: u64) {
    let st = app.state::<VoiceState>();
    let meter = app.clone();
    match Recorder::start(&config(app).mic, move |l| emit(&meter, "listening", json!(l))) {
        Err(e) => emit(app, "error", json!(e.to_string())),
        Ok(r) => {
            *st.recorder.lock() = Some(r);
            // Relâché pendant l'ouverture du micro : personne d'autre ne le refermerait.
            if st.press.load(Ordering::Relaxed) != id || !st.down.load(Ordering::Relaxed) {
                return understand(app);
            }
            duck(app, true);
            emit(app, "listening", json!(0.0));
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_secs(audio::MAX_SECONDS as u64)).await;
                if app.state::<VoiceState>().press.load(Ordering::Relaxed) == id {
                    understand(&app);
                }
            });
        }
    }
}

/// Touche relâchée.
fn key_up(app: &AppHandle) {
    let st = app.state::<VoiceState>();
    if !st.down.swap(false, Ordering::Relaxed) {
        return;
    }
    if st.recorder.lock().is_some() {
        return understand(app);
    }
    // Appui court : ouvre ou ferme la barre, sauf s'il vient de couper la voix.
    if !st.held.load(Ordering::Relaxed) && !st.muted_only.load(Ordering::Relaxed) {
        window::toggle(app);
    }
}

/// Fin de l'écoute : le son est compris, puis oublié.
fn understand(app: &AppHandle) {
    let st = app.state::<VoiceState>();
    let Some(rec) = st.recorder.lock().take() else { return };
    let app = app.clone();
    std::thread::spawn(move || {
        let sound = rec.finish();
        emit(&app, "understanding", Value::Null);
        *app.state::<VoiceState>().level.lock() = call::loudness(&sound.samples);
        let result = if sound.seconds() < 0.35 || sound.is_silent() { Ok(String::new()) } else { hear(&app, &sound) };
        drop(sound);
        deliver(&app, result);
    });
}

/// Remet la question comprise à la barre, qui la pose à Jarvis.
fn deliver(app: &AppHandle, result: AppResult<String>) {
    match result {
        Ok(t) if t.is_empty() => {
            window::release_escape(app);
            duck(app, false);
            emit(app, "error", json!("Je n'ai rien entendu. Gardez le raccourci appuyé en parlant."));
        }
        Err(e) => {
            window::release_escape(app);
            duck(app, false);
            emit(app, "error", json!(e.to_string()));
        }
        Ok(t) => {
            *app.state::<VoiceState>().question.lock() = Some(Heard { text: t, follows: false });
            emit(app, "heard", Value::Null);
            if !config(app).reply {
                window::release_escape(app);
                duck(app, false);
            } else {
                window::grab_escape(app);
                // Sans réponse vocale sous 20 s, la musique reprend son volume.
                std::thread::sleep(Duration::from_secs(20));
                let st = app.state::<VoiceState>();
                if st.player.lock().is_none() && st.recorder.lock().is_none() && !st.waking.load(Ordering::Relaxed) {
                    window::release_escape(app);
                    duck(app, false);
                }
            }
        }
    }
}

fn hear(app: &AppHandle, sound: &Sound) -> AppResult<String> {
    let raw = ears(app)?.hear(sound);
    fix(app, &raw)
}

/// Corrige les erreurs d'écoute, avec les noms des jeux connus.
fn fix(app: &AppHandle, raw: &str) -> AppResult<String> {
    let mut known: Vec<String> = games::between(&app.state::<Db>(), 0, i64::MAX)?.into_iter().map(|s| s.name).collect();
    known.sort();
    known.dedup();
    Ok(heard::correct(raw, &known))
}

// ---------------- Réponse vocale ----------------

/// Fait taire Jarvis, et abandonne ce qu'il préparait. Renvoie `true` s'il parlait.
fn hush(app: &AppHandle) -> bool {
    app.state::<VoiceState>().speech.fetch_add(1, Ordering::Relaxed);
    silence(app)
}

/// Essais : temps passé depuis le dernier mot de la question.
#[cfg_attr(not(feature = "essai"), allow(unused_variables))]
pub fn mark(app: &AppHandle, what: &str) {
    #[cfg(feature = "essai")]
    if let Some(t) = *app.state::<VoiceState>().asked.lock() {
        eprintln!("DELAI : {what} {} ms après le dernier mot", t.elapsed().as_millis());
    }
}

/// Se tait, rend Échap et la musique.
pub fn quiet(app: &AppHandle) {
    hush(app);
    if !in_call(app) {
        window::release_escape(app);
        duck(app, false);
    }
    emit(app, "idle", Value::Null);
}

/// La voix n'a pas pu lire la réponse : elle reste écrite.
pub fn failed(app: &AppHandle, e: &AppError) {
    emit(app, "error", json!(e.to_string()));
}

fn silence(app: &AppHandle) -> bool {
    let st = app.state::<VoiceState>();
    let player = st.player.lock().take();
    let speaking = player.is_some();
    if let Some(p) = player {
        p.stop();
    }
    if let Some(s) = st.spoken.lock().back_mut() {
        s.to.get_or_insert_with(Instant::now);
    }
    if speaking {
        window::release_escape(app);
        duck(app, false);
        emit(app, "idle", Value::Null);
    }
    speaking
}

/// Échap : silence maintenant, et pour la réponse en préparation.
fn escape(app: &AppHandle) {
    let st = app.state::<VoiceState>();
    st.quiet.store(true, Ordering::Relaxed);
    st.follow.store(false, Ordering::Relaxed);
    if st.waking.load(Ordering::Relaxed) {
        st.dismiss.store(true, Ordering::Relaxed);
    }
    if !hush(app) {
        window::release_escape(app);
        duck(app, false);
    }
}

/// Au-delà, une réponse est lue en plusieurs fois.
const CHUNK: usize = 300;

/// Petites phrases gardées sur le disque, dans la voix de Jarvis : elles partent aussitôt, sans dépenser de crédits.
/// Seules des formules toutes faites y vont, jamais une réponse.
fn shelf(app: &AppHandle, id: &str) -> Option<PathBuf> {
    use sha2::{Digest, Sha256};
    let name: String = Sha256::digest(id.as_bytes()).iter().take(12).map(|b| format!("{b:02x}")).collect();
    Some(root(app).ok()?.join("repliques").join(format!("{name}.pcm")))
}

fn line_id(text: &str, c: &Config) -> String {
    let s = c.style();
    format!("{}|{}|{:.2}|{text}", c.voice_id, c.render, if s.render == Render::Flash { c.speed } else { 1.0 })
}

/// Phrase déjà dite avec cette voix, s'il en reste une trace.
fn recall(app: &AppHandle, id: &str, stock: bool) -> Option<Arc<Sound>> {
    let st = app.state::<VoiceState>();
    if let Some((_, s)) = st.said.lock().iter().find(|(k, _)| k == id) {
        return Some(s.clone());
    }
    let bytes = stock.then(|| shelf(app, id)).flatten().and_then(|f| std::fs::read(f).ok()).filter(|b| b.len() > 2000)?;
    let sound = Arc::new(Sound { samples: bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect(), rate: eleven::RATE });
    keep(app, id, &sound);
    Some(sound)
}

fn keep(app: &AppHandle, id: &str, sound: &Arc<Sound>) {
    let st = app.state::<VoiceState>();
    let mut said = st.said.lock();
    if said.len() >= 40 {
        said.remove(0);
    }
    said.push((id.to_string(), sound.clone()));
}

/// Demande une phrase à ElevenLabs, ou la reprend si elle a déjà été dite. `each` reçoit la voix à mesure qu'elle arrive.
async fn fetch(app: &AppHandle, text: &str, before: &str, c: &Config, mut each: impl FnMut(&[f32], u32)) -> AppResult<Arc<Sound>> {
    if c.voice_id.is_empty() {
        return Err(AppError::msg("Choisissez une voix ElevenLabs dans Paramètres, Voix."));
    }
    let id = line_id(text, c);
    let stock = phrases::is_stock(&tone::words(text));
    if let Some(s) = recall(app, &id, stock) {
        each(&s.samples, s.rate);
        return Ok(s);
    }
    let sound = Arc::new(Service::saved()?.say(&c.voice_id, text, before, c.style(), |s| each(s, eleven::RATE)).await?);
    *app.state::<VoiceState>().linked.lock() = Some(Instant::now());
    if text.chars().count() <= 110 {
        keep(app, &id, &sound);
    }
    if let Some(file) = stock.then(|| shelf(app, &id)).flatten() {
        let bytes: Vec<u8> = sound.samples.iter().flat_map(|x| ((x.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
        let _ = file.parent().map(std::fs::create_dir_all).transpose().and_then(|_| std::fs::write(&file, bytes));
    }
    Ok(sound)
}

/// Ce qui est envoyé à ElevenLabs, en morceaux. Lues ensemble, les phrases gardent une intonation naturelle.
fn cut(text: &str, c: &Config) -> Vec<String> {
    let mut parts: Vec<String> = vec![];
    // En chiffres, les modèles rapides avalent parfois les centimes : « 74,50 € » leur est écrit en toutes lettres.
    let ready = |s: &String| if c.style().render == Render::Studio { spoken::plain(s) } else { spoken::spoken(s) };
    for s in spoken::sentences(text).iter().map(ready).filter(|s| !s.is_empty()) {
        match parts.last_mut() {
            Some(p) if p.chars().count() + s.chars().count() < CHUNK => *p += &format!(" {s}"),
            _ => parts.push(s),
        }
    }
    parts
}

/// Le moment change la façon de parler : plus bas la nuit, droit au but en partie.
fn setting(app: &AppHandle) -> tone::Setting {
    let hour = chrono::Timelike::hour(&chrono::Local::now());
    tone::Setting { night: !(6..22).contains(&hour), game: games::is_playing(app) }
}

/// Réponse dite phrase par phrase, pendant qu'elle s'écrit encore.
pub struct Utterance {
    app: AppHandle,
    id: u64,
    to: UnboundedSender<String>,
    work: tauri::async_runtime::JoinHandle<AppResult<()>>,
}

impl Utterance {
    /// Interrompue, ou remplacée par une autre : inutile de continuer.
    pub fn is_current(&self) -> bool {
        self.app.state::<VoiceState>().speech.load(Ordering::Relaxed) == self.id
    }
    pub fn say(&self, text: &str) {
        let _ = self.to.send(text.to_string());
    }
    /// Plus rien à dire : se termine avec le dernier mot.
    pub async fn end(self) -> AppResult<()> {
        drop(self.to);
        let r = self.work.await.unwrap_or(Ok(()));
        if r.is_err() {
            hush(&self.app);
            window::release_escape(&self.app);
            duck(&self.app, false);
        }
        r
    }
}

/// Une réponse à voix haute commence. `None` : il ne doit pas parler maintenant.
pub fn answer(app: &AppHandle) -> Option<Utterance> {
    let st = app.state::<VoiceState>();
    // Une nouvelle question est en train d'être posée : on ne parle pas par-dessus.
    if st.down.load(Ordering::Relaxed) || st.recorder.lock().is_some() {
        return None;
    }
    let c = config(app);
    if !c.enabled || !c.reply || st.quiet.load(Ordering::Relaxed) {
        window::release_escape(app);
        duck(app, false);
        return None;
    }
    Some(begin(app, c, true, true))
}

/// `open` : on peut le couper et enchaîner. `wait` : la réponse n'est pas prête, un mot fait patienter.
fn begin(app: &AppHandle, c: Config, open: bool, wait: bool) -> Utterance {
    hush(app);
    let id = app.state::<VoiceState>().speech.load(Ordering::Relaxed);
    let (to, from) = unbounded_channel();
    let handle = app.clone();
    let work = tauri::async_runtime::spawn(async move { perform(&handle, id, from, &c, open && c.interrupt, wait).await });
    Utterance { app: app.clone(), id, to, work }
}

/// Lit un texte, à chaque fois un peu différemment.
async fn say(app: &AppHandle, text: &str, c: &Config, open: bool) -> AppResult<()> {
    let u = begin(app, c.clone(), open, false);
    u.say(text);
    u.end().await
}

pub fn is_busy(app: &AppHandle) -> bool {
    app.state::<VoiceState>().busy.load(Ordering::Relaxed) > 0
}

/// Réponse en préparation : tant qu'elle existe, la conversation reste ouverte.
pub struct Busy(AppHandle);
pub fn busy(app: &AppHandle) -> Busy {
    app.state::<VoiceState>().busy.fetch_add(1, Ordering::Relaxed);
    Busy(app.clone())
}
impl Drop for Busy {
    fn drop(&mut self) {
        self.0.state::<VoiceState>().busy.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Le micro est-il ouvert sans qu'on ait dit « OK Jarvis » ? On parle alors peut-être à quelqu'un d'autre.
pub fn in_conversation(app: &AppHandle) -> bool {
    in_call(app) || app.state::<VoiceState>().follow.load(Ordering::Relaxed)
}

/// En conversation, « je ne sais pas faire » n'est dit qu'une fois de temps en temps.
pub fn may_say_lost(app: &AppHandle) -> bool {
    const EVERY: Duration = Duration::from_secs(90);
    if !in_conversation(app) {
        return true;
    }
    let st = app.state::<VoiceState>();
    let recent = st.lost.lock().replace(Instant::now()).map(|t| t.elapsed() < EVERY).unwrap_or(false);
    // Hors appel, on ne lui a peut-être rien demandé du tout.
    in_call(app) && !recent
}

/// Voix reçue d'avance avant de commencer : une connexion irrégulière ne s'entend pas.
const AHEAD: usize = eleven::RATE as usize * 15 / 100;
/// Au-delà, un mot fait patienter.
const PATIENCE: Duration = Duration::from_millis(1300);

/// Une nouvelle réponse, Échap, le raccourci ou une autre voix interrompt la lecture.
async fn perform(app: &AppHandle, id: u64, mut from: UnboundedReceiver<String>, c: &Config, open: bool, mut wait: bool) -> AppResult<()> {
    let st = app.state::<VoiceState>();
    let script = Arc::new(Mutex::new(String::new()));
    // Les morceaux arrivent d'un côté ; ce fil les joue, dès qu'il y en a assez et que personne ne parle.
    let (tx, rx) = channel::<(Vec<f32>, u32)>();
    let (player, volume, text) = (app.clone(), c.volume, script.clone());
    let playing = tauri::async_runtime::spawn_blocking(move || play(&player, id, text, volume, open, rx));
    let take = st.take.fetch_add(1, Ordering::Relaxed) as usize % tone::TAKES;
    let expressive = c.expressive && c.style().render.is_expressive();
    let mut director = tone::Director::new(take, setting(app));
    let mut before = String::new();
    let mut result = Ok(());
    'said: loop {
        let next = tokio::select! {
            s = from.recv() => s,
            _ = stopped(app, id) => return Ok(()),
            _ = tokio::time::sleep(PATIENCE), if wait => {
                wait = false;
                // Seulement s'il est déjà prêt : l'attendre n'aurait pas de sens.
                if let Some((text, sound)) = filler(app, c, take) {
                    script.lock().push_str(&text);
                    let _ = tx.send((sound.samples.clone(), sound.rate));
                }
                continue;
            }
        };
        wait = false;
        let Some(mut text) = next else { break };
        // Ce qui s'est écrit pendant la lecture précédente part ensemble.
        while let Ok(more) = from.try_recv() {
            text = format!("{text} {more}");
        }
        for part in cut(&text, c) {
            {
                let mut s = script.lock();
                s.push(' ');
                s.push_str(&part);
            }
            let sent = if expressive { director.part(&part) } else { part.clone() };
            let to = tx.clone();
            mark(app, "phrase prête");
            let r = fetch(app, &sent, &before, c, |s, rate| {
                let _ = to.send((s.to_vec(), rate));
            });
            // Interrompu : inutile d'attendre la fin de la voix.
            let r = tokio::select! {
                r = r => r,
                _ = stopped(app, id) => return Ok(()),
            };
            if let Err(e) = r {
                result = Err(e);
                break 'said;
            }
            before = part;
        }
    }
    drop(tx);
    let played = playing.await.unwrap_or(Ok(()));
    // Une autre réponse a pu commencer entre-temps : celle-ci ne doit pas la faire taire.
    if st.speech.compare_exchange(id, id + 1, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
        silence(app);
    }
    result.and(played)
}

/// Un mot pour faire patienter, s'il a déjà été dit avec cette voix.
fn filler(app: &AppHandle, c: &Config, take: usize) -> Option<(String, Arc<Sound>)> {
    let text = phrases::WAIT[take % phrases::WAIT.len()];
    recall(app, &line_id(text, c), true).map(|s| (text.to_string(), s))
}

/// Prépare une fois pour toutes les mots qui font patienter : une trentaine de lettres en tout.
fn stock_up(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let c = config(&app);
        for t in phrases::WAIT {
            if c.voice_id.is_empty() || !c.reply || fetch(&app, t, "", &c, |_, _| {}).await.is_err() {
                return;
            }
        }
    });
}

/// Se termine quand cette lecture n'est plus d'actualité.
async fn stopped(app: &AppHandle, id: u64) {
    while app.state::<VoiceState>().speech.load(Ordering::Relaxed) == id {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn play(app: &AppHandle, id: u64, script: Arc<Mutex<String>>, volume: f32, open: bool, voice: Receiver<(Vec<f32>, u32)>) -> AppResult<()> {
    let st = app.state::<VoiceState>();
    let current = || st.speech.load(Ordering::Relaxed) == id;
    let mut ready: Vec<f32> = vec![];
    let mut rate = eleven::RATE;
    // Le haut-parleur s'ouvre pendant que la voix se prépare.
    let opening = std::thread::spawn(Player::new);
    for (s, r) in voice.iter() {
        ready.extend(s);
        rate = r;
        if ready.len() >= AHEAD {
            break;
        }
    }
    // Quelqu'un parle : on le laisse finir. S'il pose une question, cette réponse est abandonnée.
    let limit = Instant::now() + Duration::from_secs(10);
    while st.talking.load(Ordering::Relaxed) && current() && Instant::now() < limit {
        std::thread::sleep(Duration::from_millis(40));
    }
    let p = opening.join().unwrap_or_else(|_| Err(AppError::msg("Le haut-parleur n'a pas pu s'ouvrir.")));
    if ready.is_empty() || !current() {
        if let Ok(p) = p {
            p.stop();
        }
        return Ok(());
    }
    let p = p?;
    {
        // Interrompu juste avant : personne d'autre ne l'arrêterait. Ensuite, `silence` trouvera ce lecteur.
        let mut player = st.player.lock();
        if !current() {
            p.stop();
            return Ok(());
        }
        let mut spoken = st.spoken.lock();
        spoken.push_back(Spoken { text: script, from: Instant::now(), to: None });
        let extra = spoken.len().saturating_sub(6);
        spoken.drain(..extra);
        *player = Some(p.clone());
    }
    duck(app, true);
    window::grab_escape(app);
    emit(app, "speaking", Value::Null);
    mark(app, "premier son");
    #[cfg(feature = "essai")]
    st.asked.lock().take();
    // Le micro s'ouvre avec sa voix : on peut le couper en parlant, puis enchaîner.
    if open && !in_call(app) && installed(app) && !st.follow.swap(true, Ordering::Relaxed) {
        ring(app);
    }
    let mut pour = p.pour(rate, volume);
    pour(&ready);
    for (s, _) in voice.iter() {
        pour(&s);
    }
    p.finish();
    Ok(())
}

// ---------------- Commandes ----------------

/// La barre récupère la question comprise (une seule fois).
#[tauri::command]
pub fn voice_take(state: State<'_, VoiceState>) -> Option<Heard> {
    state.question.lock().take()
}

/// Dit ce texte, comme une réponse.
#[tauri::command]
pub async fn voice_speak(app: AppHandle, text: String) -> AppResult<()> {
    match answer(&app) {
        Some(u) => {
            u.say(&text);
            u.end().await
        }
        None => Ok(()),
    }
}

#[tauri::command]
pub fn voice_stop(app: AppHandle) -> bool {
    hush(&app)
}

#[tauri::command]
pub async fn voice_status(app: AppHandle) -> AppResult<Value> {
    let mics = tauri::async_runtime::spawn_blocking(audio::mics).await.unwrap_or_default();
    Ok(json!({
        "config": config(&app),
        "installed": installed(&app),
        "installing": app.state::<VoiceState>().installing.load(Ordering::Relaxed),
        "bytes": EARS.bytes,
        "mics": mics,
        "hasKey": eleven::has_key(),
        "wakeOn": app.state::<VoiceState>().wake_on.load(Ordering::Relaxed),
        "wakeError": app.state::<VoiceState>().wake_error.lock().clone(),
    }))
}

#[tauri::command]
pub fn voice_configure(app: AppHandle, value: Config) -> AppResult<()> {
    let value = value.checked();
    if !value.enabled || !value.reply {
        hush(&app);
    }
    let old = config(&app);
    let listens = |c: &Config| (c.enabled, c.wake, c.wake_in_game, c.mic.clone(), c.duck, c.interrupt);
    let restart = listens(&old) != listens(&value);
    settings::set_raw(&app.state::<Db>(), CONFIG, &serde_json::to_value(value)?)?;
    if restart {
        app.state::<VoiceState>().changes.fetch_add(1, Ordering::Relaxed);
    }
    Ok(())
}

/// Change un seul réglage de la voix et renvoie l'ancienne valeur.
pub fn set_option(app: &AppHandle, key: &str, value: Value) -> AppResult<Value> {
    let mut c = serde_json::to_value(config(app))?;
    let old = c.get(key).cloned().ok_or_else(|| AppError::msg("Réglage inconnu"))?;
    if key == "wake" && value == true && !installed(app) {
        return Err(AppError::msg("La reconnaissance vocale n'est pas installée : ouvrez Paramètres, Voix."));
    }
    c[key] = value;
    voice_configure(app.clone(), serde_json::from_value(c)?)?;
    let _ = app.emit("jarvis://changed", "voice");
    Ok(old)
}

#[tauri::command]
pub async fn voice_install(app: AppHandle) -> AppResult<()> {
    let st = app.state::<VoiceState>();
    if st.installing.swap(true, Ordering::Relaxed) {
        return Ok(());
    }
    let result = async {
        let root = root(&app)?;
        if EARS.installed(&root) {
            return Ok(());
        }
        let mut last: Option<Instant> = None;
        EARS.install(&root, |got| match got {
            Some(g) if last.map(|l| l.elapsed() > Duration::from_millis(250)).unwrap_or(true) => {
                last = Some(Instant::now());
                let _ = app.emit("voice://install", json!({ "progress": g as f64 / EARS.bytes as f64 }));
            }
            Some(_) => {}
            None => {
                let _ = app.emit("voice://install", json!({ "progress": 1.0, "unpacking": true }));
            }
        })
        .await
    }
    .await;
    st.installing.store(false, Ordering::Relaxed);
    result
}

/// Supprime la reconnaissance vocale du disque.
#[tauri::command]
pub fn voice_uninstall(app: AppHandle) -> AppResult<()> {
    hush(&app);
    let st = app.state::<VoiceState>();
    *st.ears.lock() = None;
    let root = root(&app)?;
    if root.exists() {
        std::fs::remove_dir_all(root)?;
    }
    st.changes.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

/// Essai de la voix avec les réglages affichés.
#[tauri::command]
pub async fn voice_test_speak(app: AppHandle) -> AppResult<()> {
    let r = say(&app, "Bonjour, c'est Jarvis. Il est 14:05, et il vous reste 12,50 € pour les restos.", &config(&app), false).await;
    if r.is_err() {
        hush(&app);
        duck(&app, false);
    }
    r
}

/// Essai du micro : cinq secondes d'écoute, puis ce qui a été compris.
#[tauri::command]
pub async fn voice_test_mic(app: AppHandle) -> AppResult<String> {
    hush(&app);
    app.state::<VoiceState>().testing.store(true, Ordering::Relaxed);
    let tester = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let app = tester;
        let ears = ears(&app)?;
        let meter = app.clone();
        let rec = Recorder::start(&config(&app).mic, move |l| {
            let _ = meter.emit("voice://level", l);
        })?;
        std::thread::sleep(Duration::from_secs(5));
        let sound = rec.finish();
        if sound.is_silent() {
            return Err(AppError::msg("Aucun son reçu : vérifiez le micro choisi et son volume dans Windows."));
        }
        let t = ears.hear(&sound);
        if t.is_empty() { Err(AppError::msg("J'ai entendu un son, mais aucun mot.")) } else { Ok(heard::correct(&t, &[])) }
    })
    .await;
    app.state::<VoiceState>().testing.store(false, Ordering::Relaxed);
    result.map_err(|e| AppError::msg(e.to_string()))?
}

/// Enregistre (ou supprime) la clé ElevenLabs. Une clé refusée n'est pas gardée.
#[tauri::command]
pub async fn voice_key(key: Option<String>) -> AppResult<()> {
    if let Some(k) = &key {
        Service::new(k).check().await?;
    }
    eleven::set_key(key.as_deref())
}

/// Choisit la voix par son identifiant : elle dit une courte phrase, seule preuve qu'elle fonctionne.
/// Renvoie son nom, vide s'il n'est pas connu.
#[tauri::command]
pub async fn voice_choose(app: AppHandle, id: String) -> AppResult<String> {
    let id = eleven::voice_id(&id).ok_or_else(|| AppError::msg("Identifiant non reconnu : il contient 20 lettres et chiffres."))?;
    let name = Service::saved()?.name(&id).await?.unwrap_or_default();
    let mut c = Config { voice_id: id, voice_name: name.clone(), ..config(&app) };
    const HELLO: &str = "Bonjour, c'est Jarvis.";
    let sent = if c.expressive && c.style().render.is_expressive() { tone::Director::new(0, setting(&app)).part(HELLO) } else { HELLO.into() };
    fetch(&app, &sent, "", &c, |_, _| {}).await?;
    // Réglages relus : ils ont pu changer pendant l'essai.
    c = Config { voice_id: c.voice_id, voice_name: c.voice_name, ..config(&app) };
    settings::set_raw(&app.state::<Db>(), CONFIG, &serde_json::to_value(&c)?)?;
    // Les petites phrases de l'ancienne voix ne servent plus.
    if let Ok(r) = root(&app) {
        let _ = std::fs::remove_dir_all(r.join("repliques"));
    }
    app.state::<VoiceState>().take.store(0, Ordering::Relaxed);
    stock_up(&app);
    tauri::async_runtime::spawn(async move {
        if let Err(e) = say(&app, HELLO, &c, false).await {
            log::warn!("essai de la voix : {e}");
        }
    });
    Ok(name)
}
