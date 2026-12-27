//! « OK Jarvis » : écoute en continu, sur ce PC, quand l'utilisateur l'a activée.
//!
//! Un détecteur de parole minuscule tourne sans arrêt. Quand quelqu'un commence à parler, les deux
//! premières secondes passent par la reconnaissance vocale française. Sans « OK Jarvis », elles sont
//! oubliées aussitôt. Les détecteurs de mot-clé tout prêts, entraînés sur l'anglais, manquaient
//! presque toujours l'accent français (essais du 22/12/2026).
use super::call::{loudness, pause};
use super::heard;
use crate::error::{AppError, AppResult};
use sherpa_onnx::{VadModelConfig, VoiceActivityDetector};
use std::collections::VecDeque;
use std::path::Path;

pub const RATE: u32 = 16_000;
/// Taille des blocs attendue par le détecteur de parole.
pub const BLOCK: usize = 512;
/// Silero VAD (licence MIT).
const VAD: &[u8] = include_bytes!("silero_vad.onnx");

const fn secs(tenths: usize) -> usize {
    RATE as usize / 10 * tenths
}
/// Son gardé avant le début détecté de la parole, pour ne pas couper « OK ».
const BEFORE: usize = secs(7);
const FIRST_LOOK: usize = BEFORE + secs(16);
const SECOND_LOOK: usize = BEFORE + secs(26);
/// Silence du détecteur : en dessous, « OK… Jarvis » serait coupé en deux.
const SILENCE: f32 = 0.35;
/// Temps laissé pour poser la question après « OK Jarvis ».
const PATIENCE: usize = secs(60);
const LONGEST: usize = secs(150);
/// Sur un fond sonore (vidéo, musique), une voix proche du micro se repère à la montée du niveau.
/// On coupe juste avant : la reconnaissance suit sinon la phrase du fond et ignore celle-ci.
const RISE: f32 = 1.9;
const BURST: usize = secs(14);
/// Blocs gardés avant la montée, puis blocs servant à mesurer le fond (environ 2 s).
const LEAD: usize = 7;
const FLOOR: usize = 60;

#[derive(Debug, PartialEq)]
pub enum Step {
    Nothing,
    /// « OK Jarvis » reconnu : la question suit.
    Woke,
    Question(String),
    /// Aucune question après « OK Jarvis ».
    GaveUp,
}

enum State {
    Idle,
    /// Quelqu'un vient de parler. `true` : déjà vérifié une fois.
    Candidate(bool),
    /// Parole sans rapport, ou fond sonore, qui continue.
    Ignore,
    /// Voix plus forte que ce fond : niveau du fond, et blocs redevenus calmes.
    Burst(f32, usize),
    /// Silence en cours, et ce qui a été compris jusque-là.
    Question { quiet: usize, draft: Option<String> },
}

pub struct Wake {
    vad: VoiceActivityDetector,
    before: VecDeque<f32>,
    clip: Vec<f32>,
    /// Niveau des derniers blocs.
    levels: VecDeque<f32>,
    state: State,
    /// Niveau de la dernière question : la conversation qui suit s'y réfère.
    pub level: f32,
    /// Silence laissé avant de répondre, lu par les essais.
    #[cfg_attr(not(feature = "essai"), allow(dead_code))]
    pub waited: std::time::Duration,
}

/// Niveau des trois derniers blocs (environ 0,1 s).
fn recent(l: &VecDeque<f32>) -> f32 {
    l.iter().rev().take(3).sum::<f32>() / 3.0
}

/// Niveau habituel du fond, sans les derniers blocs. `None` tant qu'on ne l'a pas assez entendu.
fn floor(l: &VecDeque<f32>) -> Option<f32> {
    let mut v: Vec<f32> = l.iter().take(l.len().saturating_sub(4)).copied().collect();
    if v.len() < 16 {
        return None;
    }
    v.sort_by(f32::total_cmp);
    Some(v[v.len() * 6 / 10])
}

/// Détecteur de parole. `folder` : dossier des modèles de voix, où son fichier est posé. `silence` : en secondes, ce qui finit une phrase.
pub fn detector(folder: &Path, silence: f32) -> AppResult<VoiceActivityDetector> {
    let file = folder.join("silero_vad.onnx");
    if std::fs::metadata(&file).map(|m| m.len() != VAD.len() as u64).unwrap_or(true) {
        std::fs::write(&file, VAD)?;
    }
    let mut c = VadModelConfig { sample_rate: RATE as i32, num_threads: 1, provider: Some("cpu".into()), ..Default::default() };
    c.silero_vad.model = Some(file.to_string_lossy().into_owned());
    c.silero_vad.threshold = 0.5;
    c.silero_vad.min_speech_duration = 0.1;
    c.silero_vad.min_silence_duration = silence;
    c.silero_vad.max_speech_duration = 60.0;
    c.silero_vad.window_size = BLOCK as i32;
    VoiceActivityDetector::create(&c, 70.0).ok_or_else(|| AppError::msg("Le détecteur de parole n'a pas pu démarrer."))
}

impl Wake {
    pub fn new(folder: &Path) -> AppResult<Self> {
        Ok(Wake { vad: detector(folder, SILENCE)?, before: VecDeque::new(), clip: vec![], levels: VecDeque::new(), state: State::Idle, level: 0.0, waited: Default::default() })
    }

    /// Oublie tout ce qui a été entendu.
    pub fn reset(&mut self) {
        self.vad.reset();
        self.vad.clear();
        self.before.clear();
        self.clip = vec![];
        self.levels.clear();
        self.state = State::Idle;
    }

    /// Une question est en train d'être posée.
    pub fn listening(&self) -> bool {
        matches!(self.state, State::Question { .. })
    }

    /// Avance d'un bloc de son. `hear` : reconnaissance vocale.
    pub fn feed(&mut self, block: &[f32], hear: impl Fn(&[f32]) -> String) -> Step {
        self.vad.accept_waveform(block);
        // Les segments gardés par le détecteur ne servent pas ici.
        while !self.vad.is_empty() {
            self.vad.pop();
        }
        let speaking = self.vad.detected();
        self.levels.push_back((block.iter().map(|x| x * x).sum::<f32>() / block.len().max(1) as f32).sqrt());
        if self.levels.len() > FLOOR {
            self.levels.pop_front();
        }
        match &mut self.state {
            State::Idle => {
                self.before.extend(block);
                let extra = self.before.len().saturating_sub(BEFORE);
                self.before.drain(..extra);
                if speaking {
                    self.clip = self.before.drain(..).collect();
                    self.state = State::Candidate(false);
                }
            }
            State::Candidate(again) => {
                self.clip.extend(block);
                let again = *again;
                if speaking && self.clip.len() < if again { SECOND_LOOK } else { FIRST_LOOK } {
                    return Step::Nothing;
                }
                let text = hear(&self.clip);
                if heard::after_wake(&text).is_some() {
                    self.state = State::Question { quiet: 0, draft: None };
                    return Step::Woke;
                }
                // « OK… » dit lentement : on laisse le temps de finir.
                if speaking && !again && heard::starts_with_ok(&text) {
                    self.state = State::Candidate(true);
                } else {
                    self.state = State::Ignore;
                }
            }
            State::Ignore => {
                self.clip.extend(block);
                let extra = self.clip.len().saturating_sub(LEAD * BLOCK);
                self.clip.drain(..extra);
                if !speaking {
                    self.clip = vec![];
                    self.state = State::Idle;
                } else if let Some(floor) = floor(&self.levels) {
                    if recent(&self.levels) > (floor * RISE).max(0.008) {
                        self.state = State::Burst(floor, 0);
                    }
                }
            }
            State::Burst(floor, calm) => {
                self.clip.extend(block);
                *calm = if recent(&self.levels) < *floor * 1.35 { *calm + 1 } else { 0 };
                if *calm < 4 && speaking && self.clip.len() < BURST {
                    return Step::Nothing;
                }
                if self.clip.len() >= secs(6) && heard::after_wake(&hear(&self.clip)).is_some() {
                    self.state = State::Question { quiet: 0, draft: None };
                    return Step::Woke;
                }
                self.levels.clear();
                self.state = State::Ignore;
            }
            State::Question { quiet, draft } => {
                self.clip.extend(block);
                if speaking {
                    (*quiet, *draft) = (0, None);
                    if self.clip.len() < LONGEST {
                        return Step::Nothing;
                    }
                }
                *quiet += block.len();
                let (quiet_now, late) = (*quiet, self.clip.len() >= LONGEST);
                if draft.is_none() {
                    let text = hear(&self.clip);
                    // Relu en entier, « OK Jarvis » peut être transcrit autrement : on garde alors tout.
                    *draft = Some(heard::after_wake(&text).unwrap_or(text));
                }
                let question = draft.clone().unwrap_or_default();
                if question.chars().filter(|c| c.is_alphanumeric()).count() > 1 && (late || quiet_now >= pause(&question)) {
                    self.level = loudness(&self.clip);
                    self.waited = std::time::Duration::from_millis(quiet_now as u64 * 1000 / RATE as u64) + std::time::Duration::from_secs_f32(SILENCE);
                    self.reset();
                    return Step::Question(question);
                }
                if late || quiet_now >= PATIENCE {
                    self.reset();
                    return Step::GaveUp;
                }
            }
        }
        Step::Nothing
    }
}
