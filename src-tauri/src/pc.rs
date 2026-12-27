//! Les applications ouvertes : les ranger, les fermer, appuyer sur un de leurs boutons, y écrire.
//!
//! Règle absolue : la fenêtre d'un jeu n'est jamais touchée. Les boutons passent par l'accessibilité
//! de Windows, comme un lecteur d'écran : la souris ne bouge pas, et rien n'est injecté dans l'application.
use crate::{
    desktop,
    error::{AppError, AppResult},
    games, launcher,
};
use std::collections::HashSet;
use tauri::AppHandle;

/// Une application et ses fenêtres, la plus en avant d'abord.
#[derive(Clone, Debug, PartialEq)]
pub struct Running {
    pub name: String,
    pub path: String,
    pub windows: Vec<isize>,
    pub titles: Vec<String>,
    pub pids: HashSet<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Move {
    Close,
    Hide,
    Full,
    Front,
    Left,
    Right,
}

/// Volume visé, ou variation, en pour cent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Level {
    Set(i64),
    By(i64),
    Mute(bool),
}

const GAME: &str = "Je ne touche jamais à la fenêtre d'un jeu : les protections anti-triche n'aiment pas ça.";

/// Noms que Windows ne donne pas bien.
fn known_name(stem: &str) -> Option<&'static str> {
    Some(match stem {
        "explorer" => "Explorateur de fichiers",
        "msedge" => "Microsoft Edge",
        "chrome" => "Google Chrome",
        "code" => "Visual Studio Code",
        "notepad" => "Bloc-notes",
        _ => return None,
    })
}

/// Applications ouvertes, sauf Pulse, de la plus en avant à la plus en arrière.
pub fn running() -> Vec<Running> {
    let mut out: Vec<Running> = vec![];
    let me = std::process::id();
    for w in desktop::list_windows() {
        if w.pid == me {
            continue;
        }
        let Some(path) = desktop::process_path(w.pid) else { continue };
        let stem = desktop::file_stem(&path).to_lowercase();
        // Applications du Microsoft Store : un même cadre pour toutes, chacune avec son titre.
        let framed = stem == "applicationframehost";
        let id = if framed { format!("{path}|{}", w.title) } else { path.to_lowercase() };
        match out.iter_mut().find(|r| (if framed { format!("{}|{}", r.path, r.titles[0]) } else { r.path.to_lowercase() }) == id) {
            Some(r) => {
                r.windows.push(w.hwnd);
                r.titles.push(w.title);
                r.pids.insert(w.pid);
            }
            None => {
                let name = if framed {
                    w.title.clone()
                } else {
                    known_name(&stem).map(String::from).or_else(|| desktop::file_description(&path)).unwrap_or_else(|| desktop::file_stem(&path).to_string())
                };
                out.push(Running { name, path, windows: vec![w.hwnd], titles: vec![w.title], pids: [w.pid].into() });
            }
        }
    }
    out
}

/// Applications ouvertes qui portent ce nom. Vide : celle qui est devant.
pub fn find(name: &str) -> Vec<Running> {
    let mut list = running();
    if name.is_empty() {
        list.truncate(1);
        return list;
    }
    // Le nom d'abord ; sinon un titre de fenêtre (« la fenêtre YouTube »).
    let named = |r: &Running| launcher::score(&r.name, name).max(launcher::score(desktop::file_stem(&r.path), name));
    let titled = |r: &Running| r.titles.iter().map(|t| launcher::score(t, name)).fold(0.0, f32::max);
    for rate in [&named as &dyn Fn(&Running) -> f32, &titled] {
        let best = list.iter().map(rate).fold(0.0, f32::max);
        if best > 0.5 {
            return list.into_iter().filter(|r| rate(r) >= best - 0.06).collect();
        }
    }
    vec![]
}

fn guard(app: &AppHandle, r: &Running) -> AppResult<()> {
    if r.pids.iter().any(|p| games::is_one(app, *p, &r.path)) { Err(AppError::msg(GAME)) } else { Ok(()) }
}

/// Est-ce un jeu ? Alors on n'y touche pas.
pub fn is_game(app: &AppHandle, r: &Running) -> bool {
    guard(app, r).is_err()
}

pub fn act(app: &AppHandle, r: &Running, m: Move) -> AppResult<()> {
    guard(app, r)?;
    let done = match m {
        // Ses fenêtres à elle, et rien d'autre : le bureau appartient aussi à l'explorateur de fichiers, et toutes les applications
        // du Microsoft Store partagent le même programme.
        Move::Close => r.windows.iter().filter(|w| desktop::place(**w, Move::Close)).count() > 0,
        Move::Hide => r.windows.iter().filter(|w| desktop::place(**w, Move::Hide)).count() > 0,
        m => desktop::place(r.windows[0], m),
    };
    if done { Ok(()) } else { Err(AppError::msg(format!("{} n'a pas réagi.", r.name))) }
}

/// Bouton à presser sans demander : tout sauf ce qui supprime, paie, envoie ou engage.
pub fn is_risky(label: &str) -> bool {
    let l = crate::finance::norm(label);
    const RISKY: &[&str] = &[
        "supprim", "effac", "delete", "remove", "desinstall", "uninstall", "vider", "corbeille", "formater", "reinitialis", "reset", "pay", "achet", "buy", "purchase", "command", "checkout", "abonn", "subscribe", "valider l'achat",
        "envoy", "send", "publi", "poster", "post ", "partager", "share", "tweet", "bloquer", "block", "exclure", "bannir", "ban ", "kick", "signaler", "report", "quitter le serveur", "leave", "deconnect", "log out", "sign out",
        "confirm", "accept", "autoris", "allow", "oui, ", "appeler", "call", "transfer", "virement", "retirer",
    ];
    // « Oui » ou « OK » : on ne sait pas à quoi l'on répond.
    ["oui", "yes", "ok", "continuer", "continue", "valider", "appliquer", "apply", "terminer"].contains(&l.trim()) || RISKY.iter().any(|k| l.contains(k))
}

/// Un bouton trouvé dans une fenêtre.
#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub label: String,
    pub hwnd: isize,
}

/// Cherche un bouton, un onglet, un lien ou une case par ce qui est écrit dessus.
pub fn look(app: &AppHandle, r: &Running, label: &str) -> AppResult<Option<Button>> {
    guard(app, r)?;
    for hwnd in r.windows.iter().take(3) {
        if let Some(name) = ui::press(*hwnd, label, false)? {
            return Ok(Some(Button { label: name, hwnd: *hwnd }));
        }
    }
    Ok(None)
}

pub fn press(app: &AppHandle, r: &Running, b: &Button) -> AppResult<()> {
    guard(app, r)?;
    match ui::press(b.hwnd, &b.label, true)? {
        Some(_) => Ok(()),
        None => Err(AppError::msg(format!("Le bouton « {} » n'y est plus.", b.label))),
    }
}

/// Écrit dans l'application, sans jamais valider : la touche Entrée reste à l'utilisateur.
pub fn write(app: &AppHandle, r: &Running, text: &str) -> AppResult<()> {
    guard(app, r)?;
    act(app, r, Move::Front)?;
    std::thread::sleep(std::time::Duration::from_millis(350));
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    ui::write(r.windows[0], &text)
}

#[cfg(windows)]
pub use ui::{copy, focused, keys, read_items, take_keyboard, write as type_in, Key};
#[cfg(all(windows, feature = "essai"))]
pub use ui::whose_keyboard;

#[cfg(windows)]
mod ui {
    use super::*;
    use windows::core::Interface;
    use windows::Win32::Foundation::{HANDLE, HWND};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;

    fn problem(e: windows::core::Error) -> AppError {
        AppError::msg(format!("Cette application ne se laisse pas piloter ({}).", e.message().trim()))
    }

    fn automation() -> AppResult<IUIAutomation> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let a: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).map_err(problem)?;
            // Une application bloquée ne doit pas bloquer Pulse.
            if let Ok(a2) = a.cast::<IUIAutomation2>() {
                let _ = a2.SetConnectionTimeout(2000);
                let _ = a2.SetTransactionTimeout(4000);
            }
            Ok(a)
        }
    }

    const PRESSABLE: &[UIA_CONTROLTYPE_ID] = &[
        UIA_ButtonControlTypeId, UIA_SplitButtonControlTypeId, UIA_MenuItemControlTypeId, UIA_TabItemControlTypeId, UIA_HyperlinkControlTypeId, UIA_ListItemControlTypeId, UIA_TreeItemControlTypeId, UIA_CheckBoxControlTypeId,
        UIA_RadioButtonControlTypeId, UIA_ComboBoxControlTypeId,
    ];

    unsafe fn elements(a: &IUIAutomation, hwnd: isize) -> AppResult<Vec<(IUIAutomationElement, String, UIA_CONTROLTYPE_ID, bool)>> {
        let root = a.ElementFromHandle(HWND(hwnd as *mut _)).map_err(problem)?;
        let cache = a.CreateCacheRequest().map_err(problem)?;
        for p in [UIA_NamePropertyId, UIA_ControlTypePropertyId, UIA_IsEnabledPropertyId, UIA_IsOffscreenPropertyId] {
            cache.AddProperty(p).map_err(problem)?;
        }
        let all = root.FindAllBuildCache(TreeScope_Descendants, &a.ControlViewCondition().map_err(problem)?, &cache).map_err(problem)?;
        let mut out = vec![];
        for i in 0..all.Length().unwrap_or(0).min(6000) {
            let Ok(e) = all.GetElement(i) else { continue };
            let name = e.CachedName().map(|n| n.to_string()).unwrap_or_default().trim().to_string();
            if name.is_empty() || !e.CachedIsEnabled().map(|b| b.as_bool()).unwrap_or(true) {
                continue;
            }
            let kind = e.CachedControlType().unwrap_or_default();
            let seen = !e.CachedIsOffscreen().map(|b| b.as_bool()).unwrap_or(false);
            out.push((e, name, kind, seen));
        }
        Ok(out)
    }

    unsafe fn invoke(e: &IUIAutomationElement) -> windows::core::Result<()> {
        if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
            return p.Invoke();
        }
        if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
            return p.Select();
        }
        if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
            return p.Toggle();
        }
        if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId) {
            return p.Expand();
        }
        e.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId)?.DoDefaultAction()
    }

    /// Trouve l'élément qui porte ce nom, et le presse si `now`. Renvoie ce qui est écrit dessus.
    pub fn press(hwnd: isize, label: &str, now: bool) -> AppResult<Option<String>> {
        let a = automation()?;
        for round in 0..4 {
            // Discord et les navigateurs ne décrivent leur contenu qu'après une première demande.
            if round > 0 {
                std::thread::sleep(std::time::Duration::from_millis(450));
            }
            let all = unsafe { elements(&a, hwnd)? };
            let best = all
                .iter()
                .filter(|(_, _, k, _)| PRESSABLE.contains(k))
                .map(|x| {
                    let s = launcher::score(&x.1, label);
                    // À ressemblance égale : visible, puis un vrai bouton.
                    (s, s + if x.3 { 0.04 } else { 0.0 } + if x.2 == UIA_ButtonControlTypeId || x.2 == UIA_MenuItemControlTypeId { 0.02 } else { 0.0 }, x)
                })
                .filter(|(s, ..)| *s > 0.6)
                .max_by(|x, y| x.1.total_cmp(&y.1));
            if let Some((_, _, (e, name, ..))) = best {
                if now {
                    unsafe { invoke(e) }.map_err(problem)?;
                }
                return Ok(Some(name.clone()));
            }
        }
        Ok(None)
    }

    /// Noms des éléments d'une liste affichée (résultats d'une recherche).
    pub fn read_items(hwnd: isize) -> AppResult<Vec<String>> {
        let a = automation()?;
        Ok(unsafe { elements(&a, hwnd)? }.into_iter().filter(|x| x.3 && (x.2 == UIA_ListItemControlTypeId || x.2 == UIA_DataItemControlTypeId)).map(|x| x.1).collect())
    }

    /// Champ qui a le clavier : son nom, s'il se trouve dans cette application et s'il est fait pour écrire.
    pub fn focused(pids: &HashSet<u32>) -> Option<String> {
        let a = automation().ok()?;
        unsafe {
            let e = a.GetFocusedElement().ok()?;
            let kind = e.CurrentControlType().ok()?;
            let mine = pids.contains(&(e.CurrentProcessId().ok()? as u32));
            (mine && [UIA_EditControlTypeId, UIA_DocumentControlTypeId, UIA_ComboBoxControlTypeId].contains(&kind) && is_writable(&e)).then(|| e.CurrentName().map(|n| n.to_string()).unwrap_or_default())
        }
    }

    /// Donne le clavier à cette fenêtre, dans son champ de texte.
    pub fn take_keyboard(hwnd: isize) -> bool {
        let Ok(a) = automation() else { return false };
        let pid: HashSet<u32> = desktop::list_windows().into_iter().filter(|w| w.hwnd == hwnd).map(|w| w.pid).collect();
        desktop::is_foreground(hwnd) && unsafe { focus_field(&a, hwnd, &pid) }.is_some()
    }

    /// Essais : qui a le clavier.
    #[cfg(feature = "essai")]
    pub fn whose_keyboard() -> String {
        let look = || unsafe {
            let e = automation().ok()?.GetFocusedElement().ok()?;
            Some(format!("« {} » ({}, programme {})", e.CurrentName().ok()?, e.CurrentControlType().ok()?.0, e.CurrentProcessId().ok()?))
        };
        look().unwrap_or_else(|| "personne".into())
    }

    /// Une page web est aussi un « document », mais on n'y écrit pas : les lettres y seraient des raccourcis.
    unsafe fn is_writable(e: &IUIAutomationElement) -> bool {
        !e.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).and_then(|p| p.CurrentIsReadOnly()).map(|b| b.as_bool()).unwrap_or(false)
    }

    /// Donne le clavier au plus grand champ de texte de la fenêtre, et vérifie qu'il l'a pris.
    unsafe fn focus_field(a: &IUIAutomation, hwnd: isize, pids: &HashSet<u32>) -> Option<()> {
        let size = |e: &IUIAutomationElement| e.CurrentBoundingRectangle().map(|r| (r.right - r.left) as i64 * (r.bottom - r.top) as i64).unwrap_or(0);
        let root = a.ElementFromHandle(HWND(hwnd as *mut _)).ok()?;
        let mut best: Option<(i64, IUIAutomationElement)> = None;
        for kind in [UIA_EditControlTypeId, UIA_DocumentControlTypeId] {
            let want = a.CreatePropertyCondition(UIA_ControlTypePropertyId, &windows::core::VARIANT::from(kind.0)).ok()?;
            let Ok(all) = root.FindAll(TreeScope_Descendants, &want) else { continue };
            for i in 0..all.Length().unwrap_or(0).min(60) {
                let Ok(e) = all.GetElement(i) else { continue };
                let n = size(&e);
                if n > best.as_ref().map(|b| b.0).unwrap_or(0) && is_writable(&e) {
                    best = Some((n, e));
                }
            }
        }
        best?.1.SetFocus().ok()?;
        (0..12).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(60));
            focused(pids).map(|_| ())
        })
    }

    fn send(list: &[INPUT]) -> bool {
        list.chunks(40).all(|c| {
            let n = unsafe { SendInput(c, std::mem::size_of::<INPUT>() as i32) } as usize;
            std::thread::sleep(std::time::Duration::from_millis(12));
            n == c.len()
        })
    }

    fn key(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
    }

    pub enum Key {
        /// Ctrl et une lettre.
        Control(char),
        Escape,
    }

    pub fn keys(k: Key) -> bool {
        match k {
            Key::Control(c) => {
                let vk = VIRTUAL_KEY(c.to_ascii_uppercase() as u16);
                send(&[key(VK_CONTROL, 0, KEYBD_EVENT_FLAGS(0)), key(vk, 0, KEYBD_EVENT_FLAGS(0)), key(vk, 0, KEYEVENTF_KEYUP), key(VK_CONTROL, 0, KEYEVENTF_KEYUP)])
            }
            Key::Escape => send(&[key(VK_ESCAPE, 0, KEYBD_EVENT_FLAGS(0)), key(VK_ESCAPE, 0, KEYEVENTF_KEYUP)]),
        }
    }

    /// Tape un texte, à condition que cette fenêtre ait bien le clavier. Jamais de touche Entrée.
    pub fn write(hwnd: isize, text: &str) -> AppResult<()> {
        let a = automation()?;
        if !desktop::is_foreground(hwnd) {
            return Err(AppError::msg("Une autre fenêtre a pris la main : je n'écris rien."));
        }
        let pid: HashSet<u32> = desktop::list_windows().into_iter().filter(|w| w.hwnd == hwnd).map(|w| w.pid).collect();
        if focused(&pid).is_none() && unsafe { focus_field(&a, hwnd, &pid) }.is_none() {
            return Err(AppError::msg("Je ne vois pas où écrire dans cette fenêtre."));
        }
        let list: Vec<INPUT> = text.encode_utf16().flat_map(|u| [key(VIRTUAL_KEY(0), u, KEYEVENTF_UNICODE), key(VIRTUAL_KEY(0), u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)]).collect();
        for part in list.chunks(40) {
            if !desktop::is_foreground(hwnd) || !send(part) {
                return Err(AppError::msg("Une autre fenêtre a pris la main : je me suis arrêté d'écrire."));
            }
        }
        Ok(())
    }

    /// Met un texte dans le presse-papiers.
    pub fn copy(text: &str) -> bool {
        const CF_UNICODETEXT: u32 = 13;
        let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
        unsafe {
            if OpenClipboard(None).is_err() {
                return false;
            }
            let _ = EmptyClipboard();
            let ok = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2).ok().and_then(|m| {
                let p = GlobalLock(m) as *mut u16;
                if p.is_null() {
                    return None;
                }
                std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
                let _ = GlobalUnlock(m);
                SetClipboardData(CF_UNICODETEXT, HANDLE(m.0)).ok()
            });
            let _ = CloseClipboard();
            ok.is_some()
        }
    }

}

#[cfg(not(windows))]
mod ui {
    use super::*;
    pub fn press(_: isize, _: &str, _: bool) -> AppResult<Option<String>> {
        Ok(None)
    }
    pub fn write(_: isize, _: &str) -> AppResult<()> {
        Err(AppError::msg("Disponible uniquement sous Windows."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_before_risky_buttons() {
        for l in ["Supprimer le message", "Delete server", "Payer 12,99 €", "Envoyer", "Quitter le serveur", "Confirmer la commande", "Accepter et continuer", "Oui", "OK"] {
            assert!(is_risky(l), "{l}");
        }
        for l in ["Paramètres utilisateur", "Suivant", "Fichier", "Lecture", "Onglet suivant", "Actualiser", "Mode sombre"] {
            assert!(!is_risky(l), "{l}");
        }
    }
}
