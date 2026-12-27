//! Intonation de Jarvis : respirations, pauses et ton selon ce qu'il annonce.
//!
//! Le modèle v4 d'ElevenLabs joue des indications entre crochets, en anglais. Les autres modèles
//! les liraient à voix haute : elles ne leur sont jamais envoyées. Les règles suivent le sens de la
//! phrase, sans IA : le texte affiché ne change pas, et les mots prononcés non plus.
use super::spoken::sentences;
use crate::finance::norm;

/// Nombre de façons de dire une même phrase, pour ne pas la répéter à l'identique.
pub const TAKES: usize = 3;
/// Au-delà, une phrase contient une respiration.
const LONG: usize = 85;

/// Ce qui change la façon de parler, en dehors des mots.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Setting {
    /// Tard le soir ou très tôt : la voix baisse.
    pub night: bool,
    /// Pendant une partie : droit au but, sans effet.
    pub game: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mood {
    Calm,
    /// Mauvaise nouvelle ou refus : plus grave, avec un souffle.
    Worry,
    /// Question : la voix monte.
    Ask,
    /// Bonne nouvelle, politesse.
    Warm,
    /// Remarque amusée.
    Play,
    /// Alerte : ferme et net.
    Firm,
}

impl Mood {
    fn of(s: &str) -> Self {
        let n = norm(&s.replace('’', "'"));
        let has = |list: &[&str]| list.iter().any(|k| n.contains(k));
        if n.trim_end().ends_with('?') {
            Mood::Ask
        } else if has(&["attention", "surchauffe", "monte a ", "presque plein", "trop chaud", "urgent"]) {
            Mood::Firm
        } else if has(&[
            "depass", "debord", "ne reste que", "baiss", "de plus que le mois dernier", "souci", "ne repond pas", "n'arrive pas", "ne trouve", "je n'ai pas", "ne sais pas", "me depasse", "est ferme", "commence bientot", "desole", "dommage",
        ]) {
            Mood::Worry
        } else if has(&["encore un", "comme d'habitude", "sans surprise", "je m'en doutais", "si vous le dites", "avouez", "entre nous", "ca se fete"]) {
            Mood::Play
        } else if has(&["tout va bien", "tranquille", "c'est calme", "rien de prevu", "plaisir", "de rien", "bonjour", "bonsoir", "bravo", "tient bon", "tiennent", "d'epargne", "bonne nouvelle", "bonne partie", "bonne nuit", "bon courage", "je suis la"]) {
            Mood::Warm
        } else {
            Mood::Calm
        }
    }

    fn tag(self, take: usize, now: Setting) -> &'static str {
        if now.game {
            // En partie, la voix reste posée ; seule une alerte ressort.
            return if self == Mood::Firm { "[serious]" } else { "[calmly]" };
        }
        let list: [&str; TAKES] = match (self, now.night) {
            (Mood::Calm, false) => ["[calmly]", "[calmly]", "[softly]"],
            (Mood::Calm | Mood::Warm | Mood::Play, true) => ["[softly]", "[softly] [warmly]", "[quietly]"],
            (Mood::Worry, false) => ["[sighs] [deep voice]", "[exhales] [concerned]", "[deep voice]"],
            (Mood::Worry, true) => ["[softly] [concerned]", "[exhales] [softly]", "[quietly]"],
            (Mood::Ask, _) => ["[curious]", "[curious]", "[warmly]"],
            (Mood::Warm, _) => ["[warmly]", "[happy]", "[chuckles] [warmly]"],
            (Mood::Play, _) => ["[amused]", "[chuckles]", "[playfully]"],
            (Mood::Firm, _) => ["[serious]", "[serious]", "[deep voice]"],
        };
        list[take % TAKES]
    }
}

/// Coupe une longue phrase à sa virgule ou à son « et » le plus proche du milieu.
fn breathe(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    if c.len() < LONG {
        return s.to_string();
    }
    let ok = c.len() * 3 / 10..c.len() * 3 / 4;
    let cut = ok
        .filter(|&i| {
            // Une virgule suivie d'une espace n'est jamais celle d'un nombre.
            (c[i] == ',' && c.get(i + 1) == Some(&' ')) || (c[i] == ' ' && [" et ", " mais ", " puis "].iter().any(|k| c[i..].starts_with(&k.chars().collect::<Vec<_>>())))
        })
        .min_by_key(|&i| i.abs_diff(c.len() / 2));
    match cut {
        Some(i) => {
            let at = if c[i] == ',' { i + 1 } else { i };
            format!("{} [inhales]{}", c[..at].iter().collect::<String>(), c[at..].iter().collect::<String>())
        }
        None => s.to_string(),
    }
}

/// Mots réellement prononcés, une fois les indications retirées.
pub fn words(text: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in text.chars() {
        match c {
            '[' => tag = true,
            ']' => tag = false,
            c if !tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Ajoute les indications, au fil des phrases : le ton continue de l'une à l'autre.
pub struct Director {
    take: usize,
    now: Setting,
    mood: Mood,
    /// Longueur de la dernière phrase dite. 0 : rien encore.
    last: usize,
}

impl Director {
    /// `take` : quelle façon de le dire.
    pub fn new(take: usize, now: Setting) -> Self {
        Director { take, now, mood: Mood::Calm, last: 0 }
    }

    pub fn part(&mut self, text: &str) -> String {
        let mut out: Vec<String> = vec![];
        for s in sentences(text) {
            let first = self.last == 0;
            let next = Mood::of(&s);
            let mut line = String::new();
            // Le ton dure jusqu'à la prochaine indication : on ne la répète pas. La nuit, il est donné dès le début.
            if next != self.mood || (first && self.now.night) {
                let tag = next.tag(self.take, self.now);
                // Un soupir ou un rire fait déjà la pause : les deux ensemble laissent plus de deux secondes de silence.
                if !first && !["[sighs]", "[exhales]", "[chuckles]"].iter().any(|b| tag.starts_with(b)) {
                    line += "[short pause] ";
                }
                line += tag;
                line.push(' ');
            } else if self.last > 45 && !self.now.game {
                line += "[inhales] ";
            }
            self.mood = next;
            self.last = s.chars().count();
            out.push(line + &if self.now.game { s } else { breathe(&s) });
        }
        out.join(" ")
    }
}

/// Un texte entier, en une fois.
#[cfg(test)]
pub fn direct(text: &str, take: usize) -> String {
    Director::new(take, Setting::default()).part(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_meaning() {
        for (said, want) in [
            // Le ton change avec le propos, une seule fois.
            ("74,50 €. Le budget est dépassé de 14,50 €.", "74,50 €. [sighs] [deep voice] Le budget est dépassé de 14,50 €."),
            ("25 € en restaurants, hier. Je note ?", "25 € en restaurants, hier. [short pause] [curious] Je note ?"),
            ("Tout va bien, il est tranquille.", "[warmly] Tout va bien, il est tranquille."),
            ("C'est noté.", "C'est noté."),
            // Longue phrase : une respiration, jamais dans un montant.
            (
                "Demain, vous avez le dentiste à 15 h pour 1 240,50 €, puis un dîner avec Sam à 20 h au centre-ville.",
                "Demain, vous avez le dentiste à 15 h pour 1 240,50 €, [inhales] puis un dîner avec Sam à 20 h au centre-ville.",
            ),
        ] {
            assert_eq!(direct(said, 0), want);
        }
        // Une même phrase ne se dit pas toujours pareil.
        assert_ne!(direct("Rien de prévu demain.", 0), direct("Rien de prévu demain.", 1));
        assert_eq!(direct("", 0), "");
    }

    #[test]
    fn follows_the_moment() {
        let say = |now: Setting, t: &str| Director::new(0, now).part(t);
        let (night, game) = (Setting { night: true, game: false }, Setting { night: false, game: true });
        assert_eq!(say(night, "Rien de prévu demain."), "[softly] Rien de prévu demain.");
        assert_eq!(say(game, "Attention, le disque est presque plein."), "[serious] Attention, le disque est presque plein.");
        // Dite en deux fois, la réponse garde son fil.
        let mut d = Director::new(0, Setting::default());
        assert_eq!([d.part("Le budget est dépassé."), d.part("On en reparle ?")], ["[sighs] [deep voice] Le budget est dépassé.", "[short pause] [curious] On en reparle ?"]);
    }

    #[test]
    fn never_changes_the_words() {
        for t in [
            "1 240,50 € de ventes et 1 078,59 € de dépenses ce mois-ci. Depuis hier à 18:00, 2 nouvelles commandes. Le budget restaurants est dépassé de 14,50 €.",
            "Vous avez le dentiste demain à 15 h, puis un dîner avec Sam à 20 h, et une autre chose encore plus tard dans la soirée si tout va bien.",
            "Je ne trouve pas « Photoshop » sur ce PC. Je cherche sur internet ?",
            "Tranquille. Tout va bien. Bravo. Et vous ?",
        ] {
            for take in 0..TAKES {
                let d = direct(t, take);
                assert_eq!(words(&d), t, "{d}");
                assert!(d.matches('[').count() <= 2 * sentences(t).len() + 2, "trop d'indications : {d}");
            }
        }
    }
}
