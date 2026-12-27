//! Discord : vocal, micro et casque par sa commande locale officielle (RPC), réservée aux
//! applications que l'on crée soi-même. Un message, lui, est seulement écrit dans la conversation :
//! Discord interdit d'en envoyer à la place d'une personne, alors c'est elle qui appuie sur Entrée.
use super::orders::Discord;
use crate::{
    db::Db,
    error::{AppError, AppResult},
    launcher::score,
    secrets, settings,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const KEY: &str = "jarvis.discord";
const SECRET: &str = "discord-secret";
const TOKENS: &str = "discord-tokens";
const TOKEN_URL: &str = "https://discord.com/api/oauth2/token";
/// Adresse de retour à déclarer sur la page de l'application Discord. Personne n'y va jamais.
pub const REDIRECT: &str = "http://localhost";
const SCOPES: [&str; 3] = ["rpc", "rpc.voice.read", "rpc.voice.write"];

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    /// Identifiant de l'application Discord créée par l'utilisateur.
    pub client_id: String,
    /// Dernier salon rejoint : « rejoins le vocal » y retourne.
    pub last: Option<(String, String)>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct Tokens {
    access: String,
    refresh: String,
    until: i64,
}

fn config(db: &Db) -> Config {
    settings::get_raw(db, KEY).ok().flatten().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

// ---------------- Dialogue avec Discord ----------------

/// Ce que Discord répond quand il refuse.
#[derive(Debug, PartialEq)]
enum Fault {
    /// Discord n'est pas ouvert, ou ne répond pas.
    Closed,
    Refused(i64, String),
}

impl From<Fault> for AppError {
    fn from(f: Fault) -> Self {
        AppError::msg(match f {
            Fault::Closed => "Discord n'est pas ouvert, ou ne répond pas.".to_string(),
            Fault::Refused(5000, _) => "Discord n'a pas eu votre accord.".into(),
            Fault::Refused(4006 | 4009, _) => "Discord ne reconnaît plus Pulse : reliez-les dans Paramètres, Connexions.".into(),
            Fault::Refused(_, m) => format!("Discord a refusé : {m}"),
        })
    }
}

struct Wire<S> {
    s: S,
    n: u32,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Wire<S> {
    async fn frame(&mut self, op: u32, v: &Value) -> Result<(), Fault> {
        let b = v.to_string().into_bytes();
        let mut out = Vec::with_capacity(b.len() + 8);
        out.extend(op.to_le_bytes());
        out.extend((b.len() as u32).to_le_bytes());
        out.extend(b);
        self.s.write_all(&out).await.map_err(|_| Fault::Closed)?;
        self.s.flush().await.map_err(|_| Fault::Closed)
    }

    async fn read(&mut self) -> Result<Value, Fault> {
        loop {
            let mut head = [0u8; 8];
            self.s.read_exact(&mut head).await.map_err(|_| Fault::Closed)?;
            let op = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
            let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
            if len > 8 * 1024 * 1024 {
                return Err(Fault::Closed);
            }
            let mut body = vec![0u8; len];
            self.s.read_exact(&mut body).await.map_err(|_| Fault::Closed)?;
            let v: Value = serde_json::from_slice(&body).unwrap_or_default();
            match op {
                1 => return Ok(v),
                2 => return Err(Fault::Refused(v["code"].as_i64().unwrap_or(0), v["message"].as_str().unwrap_or("connexion refusée").into())),
                3 => self.frame(4, &v).await?,
                _ => {}
            }
        }
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    async fn hello(s: S, client: &str) -> Result<Self, Fault> {
        let mut w = Wire { s, n: 0 };
        w.frame(0, &json!({ "v": 1, "client_id": client })).await?;
        tokio::time::timeout(Duration::from_secs(5), w.read()).await.map_err(|_| Fault::Closed)??;
        Ok(w)
    }

    async fn ask(&mut self, cmd: &str, args: Value, patience: u64) -> Result<Value, Fault> {
        self.n += 1;
        let nonce = format!("pulse-{}", self.n);
        self.frame(1, &json!({ "cmd": cmd, "args": args, "nonce": nonce })).await?;
        let wait = async {
            loop {
                let v = self.read().await?;
                // Les nouvelles que Discord envoie de lui-même ne sont pas la réponse.
                if v["nonce"] == nonce.as_str() {
                    return if v["evt"] == "ERROR" { Err(Fault::Refused(v["data"]["code"].as_i64().unwrap_or(0), v["data"]["message"].as_str().unwrap_or("").into())) } else { Ok(v["data"].clone()) };
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(patience), wait).await.map_err(|_| Fault::Closed)?
    }
}

/// Un salon vocal : identifiant, nom, serveur.
#[derive(Clone, Debug, PartialEq)]
struct Room {
    id: String,
    name: String,
    server: String,
}

/// Cherche un salon vocal par son nom, parmi les serveurs. Plusieurs : à préciser.
async fn rooms<S: AsyncRead + AsyncWrite + Unpin>(w: &mut Wire<S>, room: &str, server: &str) -> Result<Vec<Room>, Fault> {
    let guilds = w.ask("GET_GUILDS", json!({}), 8).await?;
    let mut list: Vec<(String, String)> = guilds["guilds"].as_array().into_iter().flatten().filter_map(|g| Some((g["id"].as_str()?.to_string(), g["name"].as_str()?.to_string()))).collect();
    if !server.is_empty() {
        let best = list.iter().map(|g| score(&g.1, server)).fold(0.0, f32::max);
        list.retain(|g| best > 0.5 && score(&g.1, server) >= best - 0.01);
    }
    let mut found: Vec<(f32, Room)> = vec![];
    let mut all: Vec<Room> = vec![];
    for (id, name) in list.into_iter().take(60) {
        let c = w.ask("GET_CHANNELS", json!({ "guild_id": id }), 8).await?;
        for x in c["channels"].as_array().into_iter().flatten().filter(|x| matches!(x["type"].as_i64(), Some(2 | 13))) {
            let (Some(cid), Some(cname)) = (x["id"].as_str(), x["name"].as_str()) else { continue };
            let s = if room.is_empty() { 1.0 } else { score(cname, room) };
            let r = Room { id: cid.into(), name: cname.into(), server: name.clone() };
            if s > 0.5 {
                found.push((s, r));
            } else {
                all.push(r);
            }
        }
    }
    // « Rejoins la voc de Tom » : aucun salon ne porte ce nom, mais Tom est peut-être dans l'un d'eux.
    if found.is_empty() {
        for r in all.into_iter().take(80) {
            // Un salon réservé refuse : on passe au suivant.
            let c = match w.ask("GET_CHANNEL", json!({ "channel_id": r.id }), 8).await {
                Ok(c) => c,
                Err(Fault::Refused(..)) => continue,
                Err(e) => return Err(e),
            };
            let here = c["voice_states"].as_array().into_iter().flatten().any(|s| [&s["nick"], &s["user"]["global_name"], &s["user"]["username"]].into_iter().filter_map(Value::as_str).any(|n| is_them(n, room)));
            if here {
                return Ok(vec![r]);
            }
        }
    }
    let best = found.iter().map(|f| f.0).fold(0.0, f32::max);
    Ok(found.into_iter().filter(|(s, _)| *s >= best - 0.05).map(|(_, r)| r).collect())
}

/// Exécute un ordre vocal. Renvoie ce qu'il faut dire, et le salon rejoint.
async fn obey<S: AsyncRead + AsyncWrite + Unpin>(w: &mut Wire<S>, order: &Discord, last: Option<&(String, String)>) -> Result<(String, Option<(String, String)>), Fault> {
    let say = |t: &str| Ok((t.to_string(), None));
    match order {
        Discord::Mute(on) => {
            w.ask("SET_VOICE_SETTINGS", json!({ "mute": on }), 6).await?;
            say(if *on { "Micro coupé." } else { "Votre micro est rouvert." })
        }
        Discord::Deafen(on) => {
            w.ask("SET_VOICE_SETTINGS", json!({ "deaf": on }), 6).await?;
            say(if *on { "Vous êtes en sourdine." } else { "Vous entendez de nouveau." })
        }
        Discord::Leave => {
            w.ask("SELECT_VOICE_CHANNEL", json!({ "channel_id": null, "force": true }), 12).await?;
            say("Vous avez quitté le vocal.")
        }
        Discord::Join { room, server } => {
            let target = match last {
                Some((id, name)) if room.is_empty() && server.is_empty() => Room { id: id.clone(), name: name.clone(), server: String::new() },
                _ => {
                    let mut list = rooms(w, room, server).await?;
                    match list.len() {
                        0 if room.is_empty() => return say("Dites-moi lequel : « rejoins le vocal Général »."),
                        0 => return Ok((format!("Je ne trouve pas de vocal « {room} »."), None)),
                        1 => list.remove(0),
                        n if room.is_empty() => return Ok((format!("Il y en a {n}. Dites-moi son nom."), None)),
                        _ => {
                            let mut names: Vec<String> = list.iter().map(|r| r.server.clone()).collect();
                            names.dedup();
                            names.truncate(3);
                            return Ok((format!("Il existe sur plusieurs serveurs : {}. Lequel ?", names.join(", ")), None));
                        }
                    }
                }
            };
            w.ask("SELECT_VOICE_CHANNEL", json!({ "channel_id": target.id, "force": true }), 15).await?;
            Ok((format!("Vous êtes dans {}.", target.name), Some((target.id, target.name))))
        }
        Discord::Write { .. } | Discord::Call(_) => say(""),
    }
}

#[cfg(windows)]
async fn connect(client: &str) -> Result<Wire<impl AsyncRead + AsyncWrite + Unpin>, Fault> {
    use tokio::net::windows::named_pipe::ClientOptions;
    for i in 0..10 {
        if let Ok(p) = ClientOptions::new().open(format!(r"\\.\pipe\{}-{i}", pipe())) {
            return Wire::hello(p, client).await;
        }
    }
    Err(Fault::Closed)
}
/// Essais : un faux Discord, à côté du vrai.
#[cfg(windows)]
fn pipe() -> String {
    #[cfg(feature = "essai")]
    if let Ok(p) = std::env::var("PULSE_DISCORD") {
        return p;
    }
    "discord-ipc".into()
}
#[cfg(not(windows))]
async fn connect(_: &str) -> Result<Wire<tokio::io::DuplexStream>, Fault> {
    Err(Fault::Closed)
}

// ---------------- Accord de l'utilisateur ----------------

async fn exchange(client: &str, what: Value) -> AppResult<Tokens> {
    let secret = secrets::get(SECRET)?.ok_or_else(|| AppError::msg("Le code secret de votre application Discord manque : Paramètres, Connexions."))?;
    let mut form = json!({ "client_id": client, "client_secret": secret, "redirect_uri": REDIRECT });
    for (k, v) in what.as_object().into_iter().flatten() {
        form[k] = v.clone();
    }
    let url = token_url();
    let r = reqwest::Client::new().post(url).form(&form).timeout(Duration::from_secs(15)).send().await?;
    let ok = r.status().is_success();
    let v: Value = r.json().await.unwrap_or_default();
    let (Some(access), Some(refresh)) = (v["access_token"].as_str().filter(|_| ok), v["refresh_token"].as_str()) else {
        return Err(AppError::msg(match v["error"].as_str().unwrap_or("") {
            "invalid_client" => "L'identifiant ou le code secret de l'application Discord n'est pas le bon.".to_string(),
            "invalid_grant" => "Discord ne reconnaît plus Pulse : reliez-les de nouveau.".into(),
            e if e.contains("redirect") || v["error_description"].as_str().unwrap_or("").contains("redirect") => format!("Ajoutez {REDIRECT} dans les « Redirects » de votre application Discord."),
            e => format!("Discord a refusé la liaison ({e})."),
        }));
    };
    let t = Tokens { access: access.into(), refresh: refresh.into(), until: chrono::Utc::now().timestamp() + v["expires_in"].as_i64().unwrap_or(3600) - 3600 };
    secrets::set(TOKENS, &serde_json::to_string(&t)?)?;
    Ok(t)
}

fn token_url() -> String {
    #[cfg(feature = "essai")]
    if let Ok(u) = std::env::var("PULSE_DISCORD_TOKEN") {
        return u;
    }
    TOKEN_URL.into()
}

/// Laissez-passer encore valable, renouvelé si besoin.
async fn pass(client: &str) -> AppResult<Tokens> {
    let saved: Tokens = secrets::get(TOKENS)?.and_then(|t| serde_json::from_str(&t).ok()).ok_or_else(|| AppError::msg("Discord n'est pas encore relié à Pulse : Paramètres, Connexions."))?;
    if chrono::Utc::now().timestamp() < saved.until {
        return Ok(saved);
    }
    exchange(client, json!({ "grant_type": "refresh_token", "refresh_token": saved.refresh })).await
}

pub fn is_linked(db: &Db) -> bool {
    !config(db).client_id.is_empty() && secrets::get(TOKENS).ok().flatten().is_some()
}

/// Ordre pour le vocal ou le micro.
pub async fn voice(app: &AppHandle, order: &Discord) -> AppResult<String> {
    let db = app.state::<Db>();
    let mut c = config(&db);
    if c.client_id.is_empty() {
        return Err(AppError::msg("Reliez d'abord Discord dans Paramètres, Connexions."));
    }
    let t = pass(&c.client_id).await?;
    let mut w = connect(&c.client_id).await?;
    w.ask("AUTHENTICATE", json!({ "access_token": t.access }), 8).await?;
    let (text, joined) = obey(&mut w, order, c.last.as_ref()).await?;
    if joined.is_some() {
        c.last = joined;
        settings::set_raw(&db, KEY, &serde_json::to_value(&c)?)?;
    }
    Ok(text)
}

// ---------------- Écrire dans une conversation ----------------

/// Ce résultat du sélecteur est-il cette personne ? « Tom » trouve « Tom92, message privé », mais ni un salon ni « Thomas ».
fn is_them(item: &str, to: &str) -> bool {
    let name = item.split([',', '\n']).next().unwrap_or("").trim();
    let (n, t) = (crate::finance::norm(name), crate::finance::norm(to));
    let next = n.strip_prefix(&t).map(|r| r.chars().next());
    !name.starts_with('#') && (score(name, to) > 0.6 || matches!(next, Some(None)) || matches!(next, Some(Some(c)) if !c.is_alphabetic()))
}

/// Ouvre la conversation d'une personne par le sélecteur rapide de Discord. Chaque étape est vérifiée :
/// au moindre doute, on s'arrête sans avoir rien tapé dans une autre conversation.
#[cfg(windows)]
fn conversation(app: &AppHandle, to: &str) -> AppResult<Option<(crate::pc::Running, super::window::Aside)>> {
    use crate::{desktop, finance::norm, pc};
    let wait = |ms| std::thread::sleep(Duration::from_millis(ms));
    let Some(d) = pc::find("Discord").into_iter().find(|r| desktop::file_stem(&r.path).to_lowercase().starts_with("discord")) else {
        return Err(AppError::msg("Discord n'est pas ouvert."));
    };
    pc::act(app, &d, pc::Move::Front)?;
    wait(500);
    #[cfg(feature = "essai")]
    eprintln!("DISCORD : {} fenêtre(s), devant {}, clavier {}", d.windows.len(), desktop::is_foreground(d.windows[0]), pc::whose_keyboard());
    if !desktop::is_foreground(d.windows[0]) {
        return Ok(None);
    }
    let aside = super::window::aside(app);
    let switcher = |n: &str| ["selecteur", "switcher", "aller ?", "would you like", "rechercher"].iter().any(|k| norm(n).contains(k)) && !norm(n).contains("message");
    // Une fenêtre qui vient de passer devant n'a pas toujours encore le clavier : on le lui donne, puis on recommence.
    let opened = (0..2).any(|n| {
        if n > 0 {
            pc::keys(pc::Key::Escape);
            wait(150);
            pc::take_keyboard(d.windows[0]);
        }
        pc::keys(pc::Key::Control('k'));
        (0..6).any(|_| {
            wait(200);
            #[cfg(feature = "essai")]
            eprintln!("DISCORD : essai {n}, devant {}, clavier {}", desktop::is_foreground(d.windows[0]), pc::whose_keyboard());
            pc::focused(&d.pids).is_some_and(|n| switcher(&n))
        })
    });
    if !opened {
        pc::keys(pc::Key::Escape);
        return Ok(None);
    }
    pc::type_in(d.windows[0], to)?;
    let found = (0..8).find_map(|_| {
        wait(250);
        pc::read_items(d.windows[0]).ok()?.into_iter().find(|i| is_them(i, to))
    });
    let Some(item) = found else {
        pc::keys(pc::Key::Escape);
        pc::keys(pc::Key::Escape);
        return Err(AppError::msg(format!("Je ne trouve pas {to} dans votre Discord.")));
    };
    pc::press(app, &d, &pc::Button { label: item, hwnd: d.windows[0] })?;
    // Le champ de la conversation s'appelle « Envoyer un message à @Tom ».
    let there = (0..12).any(|_| {
        wait(250);
        pc::focused(&d.pids).is_some_and(|n| norm(&n).contains("message") && norm(&n).contains(norm(to).split(' ').next().unwrap_or("")))
    });
    Ok(there.then_some((d, aside)))
}

/// Écrit le message dans la conversation, sans l'envoyer.
#[cfg(windows)]
pub fn write(app: &AppHandle, to: &str, text: &str) -> AppResult<String> {
    use crate::pc;
    let done = conversation(app, to)?.map(|(d, _aside)| pc::type_in(d.windows[0], text)).transpose()?;
    if done.is_some() {
        return Ok("C'est écrit. Relisez, puis Entrée.".into());
    }
    if !pc::copy(text) {
        return Err(AppError::msg("Je n'ai pas réussi à ouvrir la conversation."));
    }
    Ok(format!("Le message est copié : ouvrez la conversation avec {to}, et collez-le."))
}

/// Ouvre la conversation et presse son bouton d'appel.
#[cfg(windows)]
pub fn call(app: &AppHandle, to: &str) -> AppResult<String> {
    use crate::pc;
    let Some((d, _aside)) = conversation(app, to)? else { return Err(AppError::msg(format!("Je n'ai pas réussi à ouvrir la conversation avec {to}."))) };
    for label in ["Rejoindre l'appel", "Join Call", "Démarrer un appel vocal", "Commencer un appel vocal", "Lancer un appel vocal", "Start Voice Call"] {
        if let Some(b) = pc::look(app, &d, label)? {
            pc::press(app, &d, &b)?;
            return Ok(format!("Ça sonne chez {to}."));
        }
    }
    Err(AppError::msg("Je ne vois pas le bouton d'appel dans Discord."))
}

#[cfg(not(windows))]
pub fn write(_: &AppHandle, _: &str, _: &str) -> AppResult<String> {
    Err(AppError::msg("Discord n'est pas ouvert."))
}
#[cfg(not(windows))]
pub fn call(_: &AppHandle, _: &str) -> AppResult<String> {
    Err(AppError::msg("Discord n'est pas ouvert."))
}

// ---------------- Réglages ----------------

#[tauri::command]
pub fn discord_state(app: AppHandle) -> Value {
    let db = app.state::<Db>();
    json!({ "clientId": config(&db).client_id, "hasSecret": secrets::get(SECRET).ok().flatten().is_some(), "linked": is_linked(&db), "redirect": REDIRECT })
}

/// Relie Discord : il affiche une fenêtre où l'utilisateur donne son accord.
#[tauri::command]
pub async fn discord_link(app: AppHandle, client_id: String, secret: Option<String>) -> AppResult<()> {
    let id = client_id.trim().to_string();
    if id.len() < 15 || !id.chars().all(|c| c.is_ascii_digit()) {
        return Err(AppError::msg("L'identifiant est une suite de chiffres : « Application ID » sur la page de votre application Discord."));
    }
    if let Some(s) = secret.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        secrets::set(SECRET, &s)?;
    }
    let db = app.state::<Db>();
    let c = Config { client_id: id.clone(), ..config(&db) };
    settings::set_raw(&db, KEY, &serde_json::to_value(&c)?)?;
    let mut w = connect(&id).await?;
    let r = w.ask("AUTHORIZE", json!({ "client_id": id, "scopes": SCOPES }), 180).await?;
    let code = r["code"].as_str().ok_or_else(|| AppError::msg("Discord n'a pas donné son accord."))?;
    exchange(&id, json!({ "grant_type": "authorization_code", "code": code })).await?;
    let _ = app.emit("jarvis://changed", "discord");
    Ok(())
}

#[tauri::command]
pub fn discord_unlink(app: AppHandle) -> AppResult<()> {
    for k in [SECRET, TOKENS] {
        secrets::delete(k)?;
    }
    settings::set_raw(&app.state::<Db>(), KEY, &serde_json::to_value(Config::default())?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un faux Discord : deux serveurs, trois vocaux, et l'historique de ce qu'on lui demande.
    async fn fake(mut s: tokio::io::DuplexStream) -> Vec<Value> {
        let mut seen = vec![];
        let send = |v: Value| {
            let b = v.to_string().into_bytes();
            [1u32.to_le_bytes().to_vec(), (b.len() as u32).to_le_bytes().to_vec(), b].concat()
        };
        loop {
            let mut head = [0u8; 8];
            if s.read_exact(&mut head).await.is_err() {
                return seen;
            }
            let mut body = vec![0u8; u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize];
            s.read_exact(&mut body).await.unwrap();
            let v: Value = serde_json::from_slice(&body).unwrap();
            if head[0] == 0 {
                s.write_all(&send(json!({ "cmd": "DISPATCH", "evt": "READY", "data": {} }))).await.unwrap();
                continue;
            }
            let voice = |id: &str, name: &str| json!({ "id": id, "name": name, "type": 2 });
            let data = match (v["cmd"].as_str().unwrap(), v["args"]["guild_id"].as_str()) {
                ("GET_GUILDS", _) => json!({ "guilds": [{ "id": "1", "name": "Les Potes" }, { "id": "2", "name": "Boulot" }] }),
                ("GET_CHANNELS", Some("1")) => json!({ "channels": [voice("10", "Général"), voice("11", "Détente 🎮"), { "id": "12", "name": "général", "type": 0 }] }),
                ("GET_CHANNELS", _) => json!({ "channels": [voice("20", "Général")] }),
                ("GET_CHANNEL", _) if v["args"]["channel_id"] == "11" => json!({ "id": "11", "voice_states": [{ "nick": "Léa", "user": { "username": "lea_77" } }] }),
                _ => json!({}),
            };
            // Une nouvelle sans rapport, au milieu.
            s.write_all(&send(json!({ "cmd": "DISPATCH", "evt": "VOICE_STATE_UPDATE", "data": {} }))).await.unwrap();
            let refused = v["args"]["channel_id"] == "20";
            s.write_all(&send(if refused { json!({ "cmd": v["cmd"], "evt": "ERROR", "nonce": v["nonce"], "data": { "code": 4006, "message": "non" } }) } else { json!({ "cmd": v["cmd"], "nonce": v["nonce"], "data": data }) })).await.unwrap();
            seen.push(v);
        }
    }

    async fn order(o: Discord, last: Option<(String, String)>) -> (Result<(String, Option<(String, String)>), Fault>, Vec<Value>) {
        let (a, b) = tokio::io::duplex(1 << 16);
        let h = tokio::spawn(fake(b));
        let mut w = Wire::hello(a, "123").await.unwrap();
        let r = obey(&mut w, &o, last.as_ref()).await;
        drop(w);
        (r, h.await.unwrap())
    }
    fn join(room: &str, server: &str) -> Discord {
        Discord::Join { room: room.into(), server: server.into() }
    }

    #[test]
    fn picks_the_right_person() {
        for (item, to) in [("Tom", "Tom"), ("Tom92, message privé", "tom"), ("tom_le_boss", "Tom"), ("Léa Martin\nen ligne", "Léa")] {
            assert!(is_them(item, to), "{item}");
        }
        for (item, to) in [("Thomas", "Tom"), ("#tom", "Tom"), ("Général", "Tom"), ("Tommy", "Tom")] {
            assert!(!is_them(item, to), "{item}");
        }
    }

    #[tokio::test]
    async fn joins_the_right_room() {
        let (r, seen) = order(join("détente", ""), None).await;
        let (text, joined) = r.unwrap();
        assert_eq!((text.as_str(), joined.unwrap().0.as_str()), ("Vous êtes dans Détente 🎮.", "11"));
        assert_eq!(seen.last().unwrap()["args"], json!({ "channel_id": "11", "force": true }));
        // Deux « Général » : il demande, et ne rejoint rien.
        let (r, seen) = order(join("général", ""), None).await;
        assert!(r.unwrap().0.contains("Les Potes, Boulot"));
        assert!(seen.iter().all(|v| v["cmd"] != "SELECT_VOICE_CHANNEL"));
        let (r, seen) = order(join("Général", "les potes"), None).await;
        assert_eq!(r.unwrap().0, "Vous êtes dans Général.");
        assert_eq!(seen.last().unwrap()["args"]["channel_id"], "10");
        assert!(order(join("Tartiflette", ""), None).await.0.unwrap().0.contains("Je ne trouve pas"));
        // Le salon où se trouve quelqu'un.
        assert_eq!(order(join("Léa", ""), None).await.0.unwrap().0, "Vous êtes dans Détente 🎮.");
        // Sans nom : le dernier rejoint.
        assert_eq!(order(join("", ""), Some(("11".into(), "Détente".into()))).await.1.last().unwrap()["args"]["channel_id"], "11");
    }

    #[tokio::test]
    async fn mutes_and_leaves() {
        let (r, seen) = order(Discord::Mute(true), None).await;
        assert_eq!((r.unwrap().0.as_str(), &seen[0]["args"]), ("Micro coupé.", &json!({ "mute": true })));
        assert_eq!(order(Discord::Leave, None).await.1[0]["args"]["channel_id"], Value::Null);
        let (r, _) = order(join("Général", "Boulot"), None).await;
        assert_eq!(r, Err(Fault::Refused(4006, "non".into())));
    }
}
