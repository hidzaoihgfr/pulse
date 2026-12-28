//! Les petites phrases de Jarvis : jamais deux fois la même d'affilée.
//!
//! Elles ne contiennent aucune donnée : dites une fois, elles sont gardées sur le PC avec sa voix,
//! et repartent ensuite aussitôt, sans connexion ni crédits.
use chrono::Timelike;
use std::sync::atomic::{AtomicUsize, Ordering};

type List = &'static [&'static str];

/// Pour faire patienter quand la réponse demande un peu de travail.
pub const WAIT: List = &["Voyons voir…", "Un instant…", "Je regarde…"];
pub const NOTED: List = &["C'est noté.", "Noté.", "Voilà, c'est noté."];
pub const DONE: List = &["C'est fait.", "Voilà.", "Et voilà."];
pub const THANKS: List = &["Avec plaisir.", "Je vous en prie.", "De rien."];
pub const THERE: List = &["Oui, je suis là.", "Oui ?", "Je vous écoute."];
pub const FINE: List = &["Très bien, merci. Et vous ?", "Impeccable. Et vous ?", "Tout roule. Et vous ?"];
pub const REFUSED: List = &["D'accord, je ne touche à rien.", "Très bien, on laisse.", "Comme vous voulez, j'arrête là."];
pub const LOST: List = &["Ça, je ne sais pas encore le faire.", "Là, je ne sais pas faire.", "Ça, c'est encore trop pour moi."];
pub const UNSURE: List = &["Là, je n'ai pas l'info, et je préfère ne rien inventer.", "Je n'ai rien de sûr là-dessus.", "Honnêtement, je ne sais pas."];
/// Rien dans les documents.
pub const NOWHERE: List = &["Je ne trouve pas ça dans vos documents.", "Vos documents n'en parlent pas, ou je ne l'ai pas vu.", "J'ai cherché, rien là-dessus dans vos documents."];
pub const MAY_I_LOOK: List = &["Je regarde votre écran ?", "Vous voulez que je regarde l'écran ?", "Je peux regarder votre écran, si vous voulez."];
/// Le document parle à sa place.
pub const EXCERPT: List = &["Voici ce que dit le document.", "Le passage qui en parle est juste là.", "C'est écrit ici."];
/// À la voix, quand la réponse est privée et que la lecture est coupée.
pub const SHOWN: List = &["C'est à l'écran.", "Regardez, c'est affiché.", "Je vous l'ai mis à l'écran."];
pub const CANCELLED: List = &["C'est annulé.", "Voilà, comme avant.", "Oublié, tout est comme avant."];
pub const LISTENING: &str = "Je vous écoute.";
pub const TIRED: List = &["Alors on lève le pied. Je m'occupe du reste.", "Une bonne nuit, et on n'en parle plus.", "Allez-y doucement, rien ne presse."];
pub const HAPPY: List = &["Bravo, c'est mérité !", "Ça, ça se fête. Félicitations !", "Magnifique. Je suis content pour vous."];
pub const SAD: List = &["Mauvaise journée, alors. Je reste dans le coin.", "Je suis désolé. Dites-moi si je peux aider.", "Ça arrive aux meilleurs. Demain sera plus léger."];
pub const STRESSED: List = &["Respirez un grand coup. Vous en savez plus que vous ne croyez.", "C'est normal, et ça passe dès que ça commence.", "Une chose à la fois. Ça va aller."];
pub const BORED: List = &["Un jeu, un film, ou une blague ?", "On peut arranger ça : musique, jeu, ou une blague ?"];
pub const SKILLS: List = &[
    "Vos chiffres, votre agenda, la météo, l'actualité. Je pilote aussi la musique, vos applications et Discord. Dites « mode jeu », pour voir.",
    "Un peu de tout : vos comptes, votre agenda, votre PC, votre musique. Et je retiens ce que vous me dites de vous.",
];
/// Une petite IA raconte très mal les blagues.
pub const JOKES: List = &[
    "Un zéro croise un huit. Il lui dit : jolie, la ceinture.",
    "Pourquoi les plongeurs plongent-ils en arrière ? Parce que sinon, ils tombent dans le bateau.",
    "Deux grains de sable arrivent à la plage. L'un dit à l'autre : c'est noir de monde.",
    "J'ai une blague sur les magasins. Mais elle n'a pas supermarché.",
    "Quel est le comble pour un électricien ? De ne pas être au courant.",
    "Que dit un escargot quand il croise une limace ? Oh, un naturiste.",
    "Pourquoi les fantômes mentent-ils si mal ? Parce qu'on voit clair à travers.",
    "Que fait une fraise sur un cheval ? Tagada, tagada.",
];

const MORNING: List = &["Bonjour. Bien dormi ?", "Bonjour. Par quoi on commence ?", "Bonjour. Je vous écoute."];
const DAY: List = &["Bonjour. Je vous écoute.", "Bonjour. Qu'est-ce qu'il vous faut ?", "Bonjour. Dites-moi."];
const EVENING: List = &["Bonsoir. Je vous écoute.", "Bonsoir. Bonne journée ?", "Bonsoir. Dites-moi."];
const NIGHT: List = &["Bonsoir. Encore debout ?", "Bonsoir. Il est tard, dites-moi.", "Bonsoir. Je vous écoute."];
const SEE_YOU: List = &["À bientôt.", "À tout à l'heure.", "À plus tard."];
const GOOD_EVENING: List = &["Bonne soirée.", "À bientôt, bonne soirée.", "Bonne soirée à vous."];
const GOOD_NIGHT: List = &["Bonne nuit.", "Bonne nuit, reposez-vous.", "Allez, bonne nuit."];

static TURN: AtomicUsize = AtomicUsize::new(0);

/// La suivante de la liste : deux réponses de suite ne se ressemblent pas.
pub fn pick(list: List) -> &'static str {
    list[TURN.fetch_add(1, Ordering::Relaxed) % list.len()]
}

/// Une phrase où mettre un nom : « J'ouvre {}. »
pub fn with(list: List, name: &str) -> String {
    pick(list).replacen("{}", name, 1)
}

pub fn hello(now: impl Timelike) -> &'static str {
    pick(match now.hour() {
        5..=10 => MORNING,
        11..=17 => DAY,
        18..=22 => EVENING,
        _ => NIGHT,
    })
}

pub fn bye(now: impl Timelike) -> &'static str {
    pick(match now.hour() {
        5..=17 => SEE_YOU,
        18..=21 => GOOD_EVENING,
        _ => GOOD_NIGHT,
    })
}

/// Formule toute faite, sans rien de personnel : elle peut être gardée sur le PC.
pub fn is_stock(text: &str) -> bool {
    const ALL: &[List] = &[WAIT, NOTED, DONE, THANKS, THERE, FINE, REFUSED, LOST, UNSURE, CANCELLED, MORNING, DAY, EVENING, NIGHT, SEE_YOU, GOOD_EVENING, GOOD_NIGHT, TIRED, HAPPY, SAD, STRESSED, BORED, SKILLS, JOKES, &[LISTENING]];
    ALL.iter().any(|l| l.contains(&text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_says_it_twice_in_a_row() {
        for l in [WAIT, DONE, THANKS, LOST] {
            assert_ne!(pick(l), pick(l));
        }
        assert!(is_stock(pick(NOTED)) && is_stock(LISTENING) && !is_stock("Vous avez dépensé 74,50 €."));
        assert_eq!(with(&["J'ouvre {}."], "Discord {}"), "J'ouvre Discord {}.");
    }

    #[test]
    fn knows_the_time() {
        let at = |h| chrono::NaiveTime::from_hms_opt(h, 0, 0).unwrap();
        for (h, hello_in, bye_in) in [(7, MORNING, SEE_YOU), (14, DAY, SEE_YOU), (19, EVENING, GOOD_EVENING), (23, NIGHT, GOOD_NIGHT), (2, NIGHT, GOOD_NIGHT)] {
            assert!(hello_in.contains(&hello(at(h))) && bye_in.contains(&bye(at(h))), "{h} h");
        }
    }
}
