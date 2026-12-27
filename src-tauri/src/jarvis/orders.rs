//! Ordres donnés au PC lui-même : applications, son, GlassDesk, Écho, Discord, modes.
//! Comme `command`, ce module lit une phrase et ne fait rien d'autre.
use super::command::Request;
use crate::finance::norm;
use crate::pc::{Level, Move};
use regex::Regex;
use std::sync::LazyLock;

/// Ce qu'on demande à Discord.
#[derive(Clone, Debug, PartialEq)]
pub enum Discord {
    /// Salon vocal, et serveur s'il est précisé. Vide : le premier où il y a du monde.
    Join { room: String, server: String },
    Leave,
    Mute(bool),
    Deafen(bool),
    /// Message préparé dans la conversation : Entrée reste à l'utilisateur.
    Write { to: String, text: String },
    /// Appel privé.
    Call(String),
}

/// Ce qu'on demande à GlassDesk.
#[derive(Clone, Debug, PartialEq)]
pub enum Glass {
    /// Un fond par son nom ; vide : celui de Windows.
    Paper(String),
    NextPaper,
    Freeze(bool),
    ScreenSaver,
    Bar(&'static str),
}

macro_rules! re {
    ($name:ident, $($p:expr),+) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new(&[$($p),+].concat()).expect("motif valide"));
    };
}

/// La phrase et sa version sans accents, lettre à lettre : on cherche dans l'une, on recopie l'autre.
struct Raw {
    orig: Vec<char>,
    plain: String,
}

impl Raw {
    fn new(q: &str) -> Raw {
        re!(POLITE, r"^(?:ok |okay |hey |jarvis |est-ce que |tu peux |peux-tu |pourrais-tu |tu pourrais |vous pouvez |pouvez-vous |je veux que tu |je veux |je voudrais |j'aimerais |maintenant |alors |bon |et |s'il te plait |vas-y )+");
        re!(TAIL, r"(?: s'il (?:te|vous) plait| stp| svp| merci| jarvis| maintenant| tout de suite)+$");
        let flat: String = q.replace('’', "'").replace(['\u{a0}', '\u{202f}'], " ").replace(['!', '?'], " ").replace(", ", " , ").split_whitespace().collect::<Vec<_>>().join(" ");
        let flat = flat.trim_end_matches(['.', ',', ' ']).replacen("Jarvis ,", "Jarvis", 1).replacen("jarvis ,", "jarvis", 1);
        let mut orig: Vec<char> = flat.chars().collect();
        let line = |o: &[char]| o.iter().map(|c| norm(&c.to_string()).chars().next().unwrap_or(*c)).collect::<String>();
        let mut plain = line(&orig);
        if let Some(m) = TAIL.find(&plain) {
            orig.truncate(plain[..m.start()].chars().count());
            plain = line(&orig);
        }
        if let Some(m) = POLITE.find(&plain) {
            orig.drain(..plain[..m.end()].chars().count());
            plain = line(&orig);
        }
        Raw { orig, plain }
    }

    /// Morceaux trouvés, tels qu'ils ont été dits.
    fn grab(&self, re: &Regex) -> Option<Vec<String>> {
        let c = re.captures(&self.plain)?;
        Some(
            c.iter()
                .map(|g| {
                    let Some(g) = g else { return String::new() };
                    let a = self.plain[..g.start()].chars().count();
                    self.orig[a..a + g.as_str().chars().count()].iter().collect::<String>().replace(" ,", ",").trim_matches(|c: char| matches!(c, '«' | '»' | '"' | '“' | '”' | ',' | ':') || c.is_whitespace()).to_string()
                })
                .collect(),
        )
    }
    fn has(&self, re: &Regex) -> bool {
        re.is_match(&self.plain)
    }
}

/// Nom d'une application, sans ses petits mots. Vide : la fenêtre qui est devant.
fn app_name(s: &str) -> String {
    re!(LEAD, r"^(?:(?:la |cette |ma )?fenetre(?: (?:de |du |d'))?|l'application |l'appli |l'app |le logiciel |le programme |le |la |les |l'|mon |ma |mes )+");
    let plain: String = s.chars().map(|c| norm(&c.to_string()).chars().next().unwrap_or(c)).collect();
    if ["ca", "cela", "tout ca", "la fenetre", "cette fenetre", "l'application", "l'appli", "la page", "cette page", "cette application"].contains(&plain.as_str()) {
        return String::new();
    }
    let n = LEAD.find(&plain).map(|m| plain[..m.end()].chars().count()).unwrap_or(0);
    s.chars().skip(n).collect::<String>().trim().to_string()
}

/// Ce mot désigne-t-il autre chose qu'une application ?
fn elsewhere(name: &str) -> bool {
    let n = norm(name);
    const OTHER: &[&str] = &[
        "musique", "chanson", "morceau", "titre", "piste", "video", "lecture", "volume", "son", "voix", "theme", "mode", "animation", "notification", "couleur", "taille", "depense", "transaction", "rendez-vous", "rdv", "evenement", "reunion", "rappel",
        "budget", "epargne", "euro", "agenda", "message", "appel", "conversation", "alarme", "minuteur", "lumiere", "chauffage", "jarvis", "pulse", "reponse", "activation", "mise a jour", "jeu",
    ];
    n.is_empty() || n.split_whitespace().count() > 5 || OTHER.iter().any(|w| n.split(|c: char| !(c.is_alphanumeric() || c == '-')).any(|x| x == *w || x.trim_end_matches('s') == *w))
}

/// À lire avant tout le reste : ces phrases contiennent des mots que d'autres ordres reconnaîtraient à tort.
pub fn first(q: &str) -> Option<Request> {
    let r = Raw::new(q);
    new_mode(&r).or_else(|| mode(&r)).or_else(|| discord(&r)).or_else(|| glass(&r)).or_else(|| echo(&r)).or_else(|| alerts(&r)).or_else(|| level(&r))
}

/// À lire après la musique et les réglages.
pub fn then(q: &str) -> Option<Request> {
    let r = Raw::new(q);
    press(&r).or_else(|| write(&r)).or_else(|| window(&r))
}

// ---------------- Modes ----------------

/// Couleurs de Pulse et appels : ce ne sont pas des modes à soi.
fn is_free(name: &str) -> bool {
    !["sombre", "fonce", "clair", "jour", "nuit", "noir", "blanc", "appel", "conversation", "avion", "emploi", "vocal"].contains(&norm(name).split_whitespace().next().unwrap_or(""))
}

fn mode(r: &Raw) -> Option<Request> {
    re!(ON, r"^(?:(?:active|lance|met|passe|demarre|enclenche|ouvre|allume|va|on passe|on se met|je passe|je suis)\w*(?:-(?:moi|toi|nous|le))? (?:(?:toi|moi|nous|en|sur|au|le|un|mon|notre) )*)?mode ([\w' -]{2,30})$");
    re!(OFF, r"^(?:desactive|coupe|arrete|quitte|enleve|stoppe|stop|sors|sortir|termine|fini|fin)\w* (?:(?:du|de|le|mon|notre|en|avec|nous) )*mode ([\w' -]{2,30})$");
    let (g, on) = r.grab(&OFF).map(|g| (g, false)).or_else(|| r.grab(&ON).map(|g| (g, true)))?;
    is_free(&g[1]).then(|| Request::Mode { name: g[1].clone(), on })
}

fn new_mode(r: &Raw) -> Option<Request> {
    re!(NEW, r"^(?:cree|ajoute|fais|fabrique|prepare|enregistre|invente)\w*(?:-moi)? (?:un |le |mon )?(?:nouveau )?mode ([\w' -]{2,24}?) ?(?::|,| qui | avec | pour )+ ?(.+)$");
    re!(AND, r"\s*,\s*(?:et |puis )*|\s+(?:et|puis|ensuite)\s+(?:puis |aussi )?");
    let g = r.grab(&NEW)?;
    let steps: Vec<String> = AND.split(&g[2]).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    (is_free(&g[1]) && !steps.is_empty()).then(|| Request::NewMode { name: g[1].clone(), steps })
}

// ---------------- Discord ----------------

fn discord(r: &Raw) -> Option<Request> {
    let d = |x| Some(Request::Discord(x));
    re!(WRITE, r"^(?:envoie|envoi|ecris|ecrit|dis|dit|reponds)\w* (?:un (?:petit )?(?:message|mot|mp|dm) )?(?:a|au|pour|sur) (.+?) (?:sur|via|par|dans) discord ?(?::|,|que |qu')? ?(.+)$");
    re!(WRITE_TOO, r"^(?:sur|dans) discord ?,? ?(?:envoie|envoi|ecris|ecrit|dis|dit|reponds)\w* (?:un (?:petit )?(?:message|mot|mp|dm) )?(?:a|au|pour|sur) (.+?) ?(?::|,| que | qu')+ ?(.+)$");
    re!(LEAVE, r"^(?:quitte|sors|deconnecte|raccroche|pars|coupe)\w*(?:-moi)? (?:(?:du|le|la|de|l'|moi|mon) ?)*(?:vocal|voc|salon(?: vocal)?|appel (?:sur )?discord)\b");
    re!(JOIN, r"^(?:rejoin|rejoind|connecte|va|entre|rentre|mets?-moi|met|passe)\w*(?:-moi)? (?:(?:dans|sur|en|au|a|le|la|les|l'|mon|ma|un|moi) ?)*(?:vocal|voc|salons?(?: vocal| vocaux)?|channel|chan|appel (?:sur |de |du )?discord)\b ?(?:de |du |d'|: ?)?(.*)$");
    re!(PLACE, r"^(.*?) ?(?:sur|du|de|dans) (?:le )?(?:serveur|serv) (?:de |du |d')?(.+)$");
    re!(DEAF, r"^(?:mets?|passe)\w*-moi en sourdine\b|^(?:coupe|desactive)\w* (?:mon |le )?casque\b");
    re!(HEAR, r"^(?:enleve|retire|arrete|quitte|sors)\w*(?:-moi)? (?:la |de la |de )?sourdine\b|^(?:remet|rallume|reactive|active)\w* (?:mon |le )?casque\b");
    re!(MUTE, r"^(?:coupe|mute|desactive|ferme|eteins?)\w*(?:-moi)?(?: (?:mon |le )?micro(?:phone)?)?(?: (?:sur|de|dans) discord)?$");
    re!(UNMUTE, r"^(?:remet|rallume|reactive|active|demute|unmute|rouvre|ouvre)\w*(?:-moi)?(?: (?:mon |le )?micro(?:phone)?)?(?: (?:sur|de|dans) discord)?$");
    if let Some(g) = r.grab(&WRITE).or_else(|| r.grab(&WRITE_TOO)) {
        return (!g[2].is_empty()).then(|| Request::Discord(Discord::Write { to: g[1].clone(), text: g[2].clone() }));
    }
    re!(CALL, r"^(?:appelle|appeler|telephone a|rejoin\w*|rejoind\w*) (?:l'appel (?:de |d'|avec ))?(.+?) (?:sur|via|par|dans) discord$|^rejoin\w* l'appel (?:de |d'|avec )(.+)$");
    if let Some(g) = r.grab(&CALL).filter(|g| !["vocal", "voc", "salon", "channel"].iter().any(|w| norm(&g[1]).split(' ').any(|x| x == *w))) {
        return d(Discord::Call(if g[1].is_empty() { g[2].clone() } else { g[1].clone() }));
    }
    if r.has(&DEAF) {
        return d(Discord::Deafen(true));
    }
    if r.has(&HEAR) {
        return d(Discord::Deafen(false));
    }
    let mic = r.plain.contains("micro") || r.plain.starts_with("mute") || r.plain.starts_with("demute") || r.plain.starts_with("unmute");
    if mic && r.has(&MUTE) {
        return d(Discord::Mute(true));
    }
    if mic && r.has(&UNMUTE) {
        return d(Discord::Mute(false));
    }
    if r.has(&LEAVE) {
        return d(Discord::Leave);
    }
    let g = r.grab(&JOIN)?;
    let rest = Raw { plain: g[1].chars().map(|c| norm(&c.to_string()).chars().next().unwrap_or(c)).collect(), orig: g[1].chars().collect() };
    let (room, server) = match rest.grab(&PLACE) {
        Some(p) => (p[1].clone(), p[2].clone()),
        None => (g[1].clone(), String::new()),
    };
    let clean = |s: String| if matches!(norm(&s).as_str(), "discord" | "sur discord" | "vocal") { String::new() } else { s.trim_end_matches(" sur Discord").trim_end_matches(" sur discord").to_string() };
    d(Discord::Join { room: clean(room), server: clean(server) })
}

// ---------------- GlassDesk et Écho ----------------

fn glass(r: &Raw) -> Option<Request> {
    let g = |x| Some(Request::Glass(x));
    let p = &r.plain;
    re!(SAVER, r"\b(?:ecran de veille|economiseur d'ecran|economiseur)\b");
    re!(START, r"^(?:lance|met|active|demarre|affiche|montre|ouvre)");
    if r.has(&SAVER) {
        return if r.has(&START) { g(Glass::ScreenSaver) } else { None };
    }
    re!(BAR, r"\bbarre (?:des taches|de taches|windows|de windows|du bas)\b");
    if r.has(&BAR) {
        return g(Glass::Bar(match () {
            _ if p.contains("ilot") => "ilot",
            _ if p.contains("transparent") => "transparente",
            _ if p.contains("verre") || p.contains("glace") => "verre",
            _ if p.contains("normal") || p.contains("d'origine") || p.ends_with("windows") || p.starts_with("remet") => "windows",
            _ => return None,
        }));
    }
    re!(PAPER, r"\b(?:fond(?: d'ecran|s d'ecran)?|wallpaper|papier peint)\b");
    re!(ACT, r"^(?:met|change|passe|remet|lance|choisis|je veux|suivant|autre|nouveau|enleve|retire|supprime|arrete|fige|relance|reprend|anime|prochain|fond|wallpaper)");
    if !r.has(&PAPER) || !r.has(&ACT) || p.contains("fond de") || p.contains(" a fond") {
        return None;
    }
    re!(BACK, r"^(?:enleve|retire|supprime)|\b(?:de windows|d'origine|normal|d'avant)$");
    re!(PAUSE, r"\b(?:en pause|arrete|fige|immobile)\b|^(?:arrete|fige)");
    re!(PLAY, r"^(?:relance|reprend|anime)|\ben marche$");
    re!(NEXT, r"\b(?:suivant|prochain|autre|nouveau|au hasard)\b|^change\w*(?:-moi)? (?:de |le |mon )?(?:fond(?: d'ecran)?|wallpaper|papier peint)$");
    re!(IN, r"^(?:met|passe|remet)\w*(?:-moi)? (?:le |la |les |l')?(.+?) (?:en|comme) (?:fond(?: d'ecran)?|wallpaper|papier peint)$");
    re!(NAME, r"(?:fond(?: d'ecran)?|wallpaper|papier peint)(?: anime)? ?(?:sur |a |au |avec |de la |du |de |: )?(?:le |la |les |l')?(.+)$");
    match () {
        _ if r.has(&BACK) => g(Glass::Paper(String::new())),
        _ if r.has(&PAUSE) => g(Glass::Freeze(true)),
        _ if r.has(&PLAY) => g(Glass::Freeze(false)),
        _ if r.has(&NEXT) => g(Glass::NextPaper),
        _ => r.grab(&IN).or_else(|| r.grab(&NAME)).filter(|c| !c[1].is_empty()).and_then(|c| g(Glass::Paper(c[1].clone()))),
    }
}

fn echo(r: &Raw) -> Option<Request> {
    re!(SECOND, r"\b(?:(?:deuxieme|second|2e|2eme) ecran|ecran (?:du|de mon) (?:pc )?portable|echo|(?:pc )?portable en (?:deuxieme |second )?ecran)\b");
    re!(ON, r"^(?:connecte|reconnecte|branche|relie|active|reactive|allume|rallume|remet|met|utilise)");
    re!(OFF, r"^(?:deconnecte|debranche|coupe|arrete|stoppe|stop|eteins?|desactive|enleve|retire)");
    if !r.has(&SECOND) {
        return None;
    }
    if r.has(&OFF) { Some(Request::Echo(false)) } else { r.has(&ON).then_some(Request::Echo(true)) }
}

// ---------------- Initiatives ----------------

fn alerts(r: &Raw) -> Option<Request> {
    re!(OFF, r"^(?:coupe|arrete|desactive|stoppe|stop|plus de|enleve)\w* (?:avec )?(?:toutes )?(?:tes |les |vos |des )?(?:alertes?|initiatives?|avertissements?)\b|^(?:arrete|cesse)\w* de me (?:prevenir|deranger|parler tout seul|avertir)|^ne me (?:previens|deranges?|avertis) plus");
    re!(ON, r"^(?:remet|reactive|active|rallume|reprend)\w* (?:toutes )?(?:tes |les |vos )?(?:alertes?|initiatives?|avertissements?)\b|^(?:previens|avertis)-moi (?:a nouveau|de nouveau)");
    re!(POINT, r"^(?:(?:fais|donne|dis|redonne|lis|refais)\w*(?:-moi)? )?(?:le |mon |un )?(?:point|topo|brief|briefing) (?:du matin|de la journee|du jour)$");
    if r.has(&OFF) {
        return Some(Request::Alerts(false));
    }
    if r.has(&ON) {
        return Some(Request::Alerts(true));
    }
    r.has(&POINT).then_some(Request::Morning)
}

// ---------------- Son ----------------

fn level(r: &Raw) -> Option<Request> {
    let p = &r.plain;
    re!(WHOLE, r"\b(?:volume|son) (?:du pc|du ordinateur|de l'ordinateur|de l'ordi|du systeme|de windows|general|principal|global)\b");
    re!(APP, r"^(\w+)(?:-moi)? (?:le |du )?(?:volume|son) (?:de |du |d'|sur )(.+?)(?: (?:a|de) (\d{1,3}) ?(?:%|pour cent)?)?$");
    re!(TO, r"^(met|regle|baisse|monte|descend|passe|remet)\w* (.+?) (a|de) (\d{1,3}) ?(?:%|pour cent)(?: (?:de|du) (?:volume|son))?$");
    re!(NUMBER, r"\b(a |de )?(\d{1,3}) ?(?:%|pour cent)?$");
    let up = |v: &str| ["monte", "augment", "hauss", "pouss"].iter().any(|k| v.starts_with(k));
    let down = |v: &str| ["baiss", "diminu", "redui", "descend"].iter().any(|k| v.starts_with(k));
    let off = |v: &str| ["coup", "mute", "desactiv", "etei", "enlev", "retir"].iter().any(|k| v.starts_with(k));
    let on = |v: &str| ["remet", "retabli", "rallum", "reactiv", "activ"].iter().any(|k| v.starts_with(k));
    let make = |verb: &str, n: Option<i64>, by: bool| {
        Some(match n.filter(|n| *n <= 100) {
            Some(n) if by && down(verb) => Level::By(-n),
            Some(n) if by && up(verb) => Level::By(n),
            Some(n) => Level::Set(n),
            None if up(verb) => Level::By(15),
            None if down(verb) => Level::By(-15),
            None if off(verb) => Level::Mute(true),
            None if on(verb) => Level::Mute(false),
            None => return None,
        })
    };
    let verb = p.split_whitespace().next().unwrap_or("");
    if r.has(&WHOLE) {
        let n = NUMBER.captures(p);
        let by = n.as_ref().and_then(|c| c.get(1)).map(|m| m.as_str() == "de ").unwrap_or(false);
        return make(verb, n.and_then(|c| c[2].parse().ok()), by).map(|level| Request::Level { name: String::new(), level });
    }
    // La musique a ses propres ordres, avec le bon lecteur.
    let music = |n: &str| elsewhere(n) || n.starts_with(|c: char| c.is_ascii_digit()) || ["spotify", "deezer"].contains(&norm(n).as_str());
    if let Some(g) = r.grab(&APP) {
        let name = app_name(&g[2]);
        if !music(&name) {
            let by = p.contains(&format!(" de {}", g[3])) && !g[3].is_empty();
            return make(verb, g[3].parse().ok(), by).map(|level| Request::Level { name, level });
        }
        return None;
    }
    let g = r.grab(&TO)?;
    let name = app_name(&g[2]);
    if music(&name) {
        return None;
    }
    make(verb, g[4].parse().ok(), g[3] == "de").map(|level| Request::Level { name, level })
}

// ---------------- Fenêtres ----------------

fn press(r: &Raw) -> Option<Request> {
    re!(PRESS, r"^(?:clique\w*|cliquer|clic|appuie\w*|appuyer|appuyez)(?:-moi)? (?:sur )?(?:le |la |l'|les )?(?:bouton |onglet |lien |case |menu )?(.+?)(?: (?:dans|sur) (?:la fenetre (?:de |d'|du )?|l'application |l'appli )?(.+))?$");
    let g = r.grab(&PRESS)?;
    (!g[1].is_empty() && !norm(&g[1]).starts_with("entree")).then(|| Request::Press { label: g[1].clone(), name: app_name(&g[2]) })
}

fn write(r: &Raw) -> Option<Request> {
    re!(INTO, r"^(?:ecris|ecrit|ecrire|ecrivez|tape|tapez|taper|saisis|saisir)(?:-moi)? ?:? ?(.+) (?:dans|sur) (?:la fenetre (?:de |d'|du )?|l'application |l'appli )?(.+)$");
    re!(HERE, r"^(?:ecris|ecrit|ecrire|ecrivez|tape|tapez|taper|saisis|saisir)(?:-moi)? ?:? ?(.+)$");
    re!(TO_WHOM, r"^(?:a|au|aux|lui|leur) ");
    if let Some(g) = r.grab(&INTO).filter(|g| !elsewhere(&g[2]) && norm(&g[2]).split_whitespace().count() <= 4) {
        return (!TO_WHOM.is_match(&norm(&g[1]))).then(|| Request::Write { text: g[1].clone(), name: app_name(&g[2]) });
    }
    let g = r.grab(&HERE)?;
    (!TO_WHOM.is_match(&norm(&g[1])) && !g[1].is_empty()).then(|| Request::Write { text: g[1].clone(), name: String::new() })
}

fn window(r: &Raw) -> Option<Request> {
    re!(ALL, r"^(?:reduis|reduit|reduire|minimise|cache|masque|range)\w* (?:tout|toutes les (?:fenetres|applications|applis)|les fenetres|mes fenetres)$|^(?:montre|affiche|va sur|retourne sur|reviens au)\w*(?:-moi)? (?:le |mon )?bureau$");
    re!(AGAIN, r"^(?:remet|ressors|reaffiche|retabli)\w* (?:toutes )?(?:les|mes) fenetres$");
    re!(CLOSE, r"^(?:ferme\w*|quitte\w*)(?:-moi)? (.+)$");
    re!(HIDE, r"^(?:reduis|reduit|reduire|minimise\w*|cache\w*|masque\w*|range\w*)(?:-moi)? (.+)$");
    re!(FULL, r"^(?:agrandi\w*|maximise\w*)(?:-moi)? (.+)$");
    re!(FULL_TOO, r"^(?:met|mets|mettre|passe\w*)(?:-moi)? (.+) en (?:grand|plein ecran|pleine page)$");
    re!(SIDE, r"^(?:met|mets|mettre|place\w*|cale\w*|colle\w*|deplace\w*|pousse\w*|range\w*)(?:-moi)? (.+) (?:a|a la|sur la|vers la) (gauche|droite)$");
    re!(FRONT, r"^(?:passe\w*|bascule\w*|retourne\w*|reviens|revient|revenir) (?:sur|a|dans|vers) (.+)$|^(?:affiche|montre)\w*(?:-moi)? (?:la )?fenetre (?:de |du |d')?(.+)$|^(?:met|mets|ramene)(?:-moi)? (.+) (?:devant|au premier plan)$");
    if r.has(&ALL) {
        return Some(Request::Desktop(true));
    }
    if r.has(&AGAIN) {
        return Some(Request::Desktop(false));
    }
    let (name, act) = if let Some(g) = r.grab(&SIDE) {
        (g[1].clone(), if norm(&g[2]) == "gauche" { Move::Left } else { Move::Right })
    } else if let Some(g) = r.grab(&FULL_TOO).or_else(|| r.grab(&FULL)) {
        (g[1].clone(), Move::Full)
    } else if let Some(g) = r.grab(&CLOSE) {
        (g[1].clone(), Move::Close)
    } else if let Some(g) = r.grab(&HIDE) {
        (g[1].clone(), Move::Hide)
    } else {
        let g = r.grab(&FRONT)?;
        (g[1..].iter().find(|x| !x.is_empty())?.clone(), Move::Front)
    };
    let front = app_name(&name).is_empty();
    // « Ferme tout » serait trop risqué, et « ferme les yeux » n'est pas une application.
    let odd = ["tout", "yeux", "porte", "bouche", "suivant", "suivante", "precedent", "precedente", "autre chose"].iter().any(|w| norm(&name).split_whitespace().any(|x| x == *w));
    // « Ferme le jeu » est compris, pour pouvoir expliquer pourquoi c'est non.
    let game = norm(&name).split_whitespace().any(|w| w == "jeu");
    (front || game || !(odd || elsewhere(&app_name(&name)))).then(|| Request::Window { name: app_name(&name), act })
}

#[cfg(test)]
mod tests {
    use super::super::command::parse;
    use super::*;

    fn day() -> chrono::NaiveDate {
        "2026-12-27".parse().unwrap()
    }
    fn one(q: &str) -> Request {
        let r = parse(q, day());
        assert_eq!(r.len(), 1, "{q} : {r:?}");
        r.into_iter().next().unwrap()
    }
    fn window(name: &str, act: Move) -> Request {
        Request::Window { name: name.into(), act }
    }
    fn level(name: &str, level: Level) -> Request {
        Request::Level { name: name.into(), level }
    }

    #[test]
    fn handles_windows() {
        for (q, want) in [
            ("Ferme Discord.", window("Discord", Move::Close)),
            ("Jarvis, quitte Spotify s'il te plaît", window("Spotify", Move::Close)),
            ("Ferme la fenêtre", window("", Move::Close)),
            ("Tu peux réduire Chrome ?", window("Chrome", Move::Hide)),
            ("Mets Discord à droite", window("Discord", Move::Right)),
            ("Mets la fenêtre de Visual Studio Code à gauche", window("Visual Studio Code", Move::Left)),
            ("Agrandis Firefox", window("Firefox", Move::Full)),
            ("Passe sur Discord", window("Discord", Move::Front)),
            ("Montre-moi le bureau", Request::Desktop(true)),
            ("Range toutes les fenêtres", Request::Desktop(true)),
            ("Remets les fenêtres", Request::Desktop(false)),
            ("Ferme le jeu", window("jeu", Move::Close)),
        ] {
            assert_eq!(one(q), want, "{q}");
        }
        for q in ["Ferme les yeux", "Ferme tout", "Passe à la suivante"] {
            assert!(!matches!(parse(q, day()).first(), Some(Request::Window { .. })), "{q}");
        }
    }

    #[test]
    fn sets_the_sound_of_one_app() {
        for (q, want) in [
            ("Baisse le son de Discord", level("Discord", Level::By(-15))),
            ("Mets le volume de Chrome à 30 %", level("Chrome", Level::Set(30))),
            ("Mets Discord à 40 %", level("Discord", Level::Set(40))),
            ("Coupe le son de Firefox", level("Firefox", Level::Mute(true))),
            ("Remets le son de Firefox", level("Firefox", Level::Mute(false))),
            ("Mets le volume du PC à 50", level("", Level::Set(50))),
            ("Baisse le volume général de 10", level("", Level::By(-10))),
        ] {
            assert_eq!(one(q), want, "{q}");
        }
        // La musique garde ses ordres.
        for q in ["Baisse le son", "Mets le volume à 30", "Baisse le volume de la musique", "Coupe le son de la musique"] {
            assert!(matches!(one(q), Request::Media(_)), "{q}");
        }
    }

    #[test]
    fn presses_and_writes() {
        assert_eq!(one("Clique sur Paramètres dans Discord"), Request::Press { label: "Paramètres".into(), name: "Discord".into() });
        assert_eq!(one("Appuie sur le bouton « Se connecter »"), Request::Press { label: "Se connecter".into(), name: String::new() });
        assert_eq!(one("Écris bonjour tout le monde dans le Bloc-notes"), Request::Write { text: "bonjour tout le monde".into(), name: "Bloc-notes".into() });
        assert!(matches!(one("Écris à Sam : j'arrive"), Request::Tell { .. }));
    }

    #[test]
    fn talks_to_discord() {
        let d = |q: &str| match one(q) {
            Request::Discord(d) => d,
            r => panic!("{q} : {r:?}"),
        };
        let join = |r: &str, s: &str| Discord::Join { room: r.into(), server: s.into() };
        for (q, want) in [
            ("Rejoins le vocal Général", join("Général", "")),
            ("Rejoins la voc Détente sur le serveur des Potes", join("Détente", "des Potes")),
            ("Connecte-moi au salon Gaming", join("Gaming", "")),
            ("Rejoins le vocal", join("", "")),
            ("Rejoins la voc de Tom", join("Tom", "")),
            ("Quitte le vocal", Discord::Leave),
            ("Appelle Tom sur Discord", Discord::Call("Tom".into())),
            ("Rejoins l'appel de Léa", Discord::Call("Léa".into())),
            ("Rejoins le vocal Général sur Discord", join("Général", "")),
            ("Coupe mon micro sur Discord", Discord::Mute(true)),
            ("Remets mon micro", Discord::Mute(false)),
            ("Mets-moi en sourdine", Discord::Deafen(true)),
            ("Enlève la sourdine", Discord::Deafen(false)),
            ("Écris à Tom sur Discord : j'arrive dans 5 minutes", Discord::Write { to: "Tom".into(), text: "j'arrive dans 5 minutes".into() }),
            ("Envoie un message à Tom sur Discord que je suis en retard", Discord::Write { to: "Tom".into(), text: "je suis en retard".into() }),
        ] {
            assert_eq!(d(q), want, "{q}");
        }
    }

    #[test]
    fn drives_glassdesk_and_echo() {
        let g = |q: &str| match one(q) {
            Request::Glass(g) => g,
            r => panic!("{q} : {r:?}"),
        };
        for (q, want) in [
            ("Mets le fond d'écran Aurore", Glass::Paper("Aurore".into())),
            ("Mets la pluie en fond d'écran", Glass::Paper("pluie".into())),
            ("Change de fond d'écran", Glass::NextPaper),
            ("Remets le fond d'écran de Windows", Glass::Paper(String::new())),
            ("Mets le fond d'écran en pause", Glass::Freeze(true)),
            ("Lance l'écran de veille", Glass::ScreenSaver),
            ("Mets la barre des tâches en îlot", Glass::Bar("ilot")),
            ("Rends-moi la barre des tâches normale", Glass::Bar("windows")),
        ] {
            assert_eq!(g(q), want, "{q}");
        }
        assert_eq!(one("Connecte le deuxième écran"), Request::Echo(true));
        assert_eq!(one("Coupe le deuxième écran"), Request::Echo(false));
        assert!(matches!(one("Ouvre Écho"), Request::Open { .. }));
    }

    #[test]
    fn knows_modes() {
        let m = |name: &str, on| Request::Mode { name: name.into(), on };
        for (q, want) in [("Mode jeu", m("jeu", true)), ("Lance le mode jeu", m("jeu", true)), ("Passe en mode cinéma", m("cinéma", true)), ("Désactive le mode jeu", m("jeu", false)), ("Quitte le mode travail", m("travail", false))] {
            assert_eq!(one(q), want, "{q}");
        }
        assert!(matches!(one("Passe en mode sombre"), Request::Setting { .. }));
        assert_eq!(
            one("Crée un mode streaming : ouvre OBS, coupe les notifications et mets le volume à 30"),
            Request::NewMode { name: "streaming".into(), steps: vec!["ouvre OBS".into(), "coupe les notifications".into(), "mets le volume à 30".into()] }
        );
    }

    #[test]
    fn can_be_hushed() {
        for (q, on) in [("Arrête de me prévenir", false), ("Coupe tes alertes", false), ("Réactive tes alertes", true)] {
            assert_eq!(one(q), Request::Alerts(on), "{q}");
        }
        assert_eq!(one("Fais-moi le point du matin"), Request::Morning);
    }

    #[test]
    fn chains_orders() {
        let r = parse("Ouvre Discord, mets la musique et baisse le volume", day());
        assert!(matches!(r[..], [Request::Open { .. }, Request::Media(_), Request::Media(_)]), "{r:?}");
        let r = parse("Ferme Chrome puis mets le fond d'écran Aurore et lance Rocket League", day());
        assert!(matches!(r[..], [Request::Window { .. }, Request::Glass(_), Request::Open { .. }]), "{r:?}");
    }
}
