//! Accès au bureau Windows : fenêtre active, fenêtres ouvertes, nom lisible d'un programme.
//! Tout fonctionne sans droits administrateur. Hors Windows, ces fonctions ne renvoient rien.

/// Fenêtre qui recouvre tout un écran, barre des tâches comprise.
pub struct Fullscreen {
    pub pid: u32,
    pub title: String,
}

/// Fenêtre ordinaire, comme dans la barre des tâches.
pub struct Win {
    pub hwnd: isize,
    pub pid: u32,
    pub title: String,
}

#[cfg(windows)]
pub use imp::*;

#[cfg(windows)]
mod imp {
    use super::{Fullscreen, Win};
    use crate::pc::Move;
    use std::collections::HashSet;
    use windows::core::{HSTRING, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, RECT, TRUE, WPARAM};
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetExitCodeProcess, OpenProcess, QueryFullProcessImageNameW, SetPriorityClass, BELOW_NORMAL_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
        PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::*;

    const STILL_ACTIVE: u32 = 259;

    fn window_pid(hwnd: HWND) -> u32 {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        pid
    }

    fn window_title(hwnd: HWND) -> String {
        let mut buf = [0u16; 512];
        let n = unsafe { GetWindowTextW(hwnd, &mut buf) }.max(0) as usize;
        String::from_utf16_lossy(&buf[..n]).trim().to_string()
    }

    pub fn foreground_pid() -> Option<u32> {
        let hwnd = unsafe { GetForegroundWindow() };
        (!hwnd.is_invalid()).then(|| window_pid(hwnd)).filter(|p| *p != 0)
    }

    /// Affiche une fenêtre au premier plan sans lui donner la main (le jeu garde le clavier).
    pub fn show_inactive(hwnd: isize) {
        unsafe {
            let _ = SetWindowPos(HWND(hwnd as *mut _), HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }

    pub fn hide_window(hwnd: isize) {
        unsafe {
            let _ = ShowWindow(HWND(hwnd as *mut _), SW_HIDE);
        }
    }

    pub fn is_foreground(hwnd: isize) -> bool {
        unsafe { GetForegroundWindow() }.0 as isize == hwnd
    }

    /// Pulse passe après les autres programmes sur le processeur, ou reprend sa place normale.
    pub fn yield_cpu(on: bool) {
        unsafe {
            let _ = SetPriorityClass(GetCurrentProcess(), if on { BELOW_NORMAL_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS });
        }
    }

    /// Partie visible d'une fenêtre, sans l'ombre que Windows ajoute autour.
    unsafe fn frame(hwnd: HWND) -> Option<RECT> {
        let mut r = RECT::default();
        let seen = DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32);
        (seen.is_ok() || GetWindowRect(hwnd, &mut r).is_ok()).then_some(r)
    }

    /// Fenêtre affichée et pleine. Les surimpressions (Discord, NVIDIA…) sont transparentes : elles ne cachent rien.
    unsafe fn hides(hwnd: HWND) -> bool {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return false;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if ex & (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) != 0 {
            return false;
        }
        if ex & WS_EX_NOREDIRECTIONBITMAP.0 != 0 {
            // Peut être transparente, sauf le cadre des applications du Microsoft Store.
            let mut buf = [0u16; 64];
            let n = GetClassNameW(hwnd, &mut buf).max(0) as usize;
            if String::from_utf16_lossy(&buf[..n]) != "ApplicationFrameWindow" {
                return false;
            }
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
        cloaked == 0
    }

    /// Cette fenêtre montre-t-elle quelque chose ? Non si elle est réduite, ou recouverte en entier par une autre.
    pub fn on_screen(hwnd: isize) -> bool {
        let me = HWND(hwnd as *mut _);
        unsafe {
            if !IsWindowVisible(me).as_bool() || IsIconic(me).as_bool() {
                return false;
            }
            let Some(mut r) = frame(me) else { return true };
            // Agrandie, une fenêtre peut dépasser un peu de son écran.
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if GetMonitorInfoW(MonitorFromWindow(me, MONITOR_DEFAULTTONEAREST), &mut info).as_bool() {
                let m = info.rcMonitor;
                if r.right - r.left >= m.right - m.left - 40 {
                    r = RECT { left: r.left.max(m.left), top: r.top.max(m.top), right: r.right.min(m.right), bottom: r.bottom.min(m.bottom) };
                }
            }
            // Fenêtres placées devant, de la plus proche à la plus haute.
            let mut above = GetWindow(me, GW_HWNDPREV);
            for _ in 0..1000 {
                let Ok(w) = above else { break };
                if w.is_invalid() {
                    break;
                }
                if hides(w) && frame(w).map(|f| f.left <= r.left && f.top <= r.top && f.right >= r.right && f.bottom >= r.bottom).unwrap_or(false) {
                    return false;
                }
                above = GetWindow(w, GW_HWNDPREV);
            }
            true
        }
    }

    /// Fenêtre active si elle est en plein écran (exclusif ou sans bordure).
    pub fn fullscreen_foreground() -> Option<Fullscreen> {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_invalid() || !IsWindowVisible(hwnd).as_bool() {
                return None;
            }
            // Une fenêtre simplement agrandie garde sa barre de titre : ce n'est pas du plein écran.
            if GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0 {
                return None;
            }
            let mut rect = RECT::default();
            GetWindowRect(hwnd, &mut rect).ok()?;
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if !GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info).as_bool() {
                return None;
            }
            let m = info.rcMonitor;
            if rect.left > m.left || rect.top > m.top || rect.right < m.right || rect.bottom < m.bottom {
                return None;
            }
            let pid = window_pid(hwnd);
            (pid != 0).then(|| Fullscreen { pid, title: window_title(hwnd) })
        }
    }

    /// Chemin du programme, seulement si le processus tourne encore.
    pub fn process_path(pid: u32) -> Option<String> {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut code = 0u32;
            let alive = GetExitCodeProcess(h, &mut code).is_ok() && code == STILL_ACTIVE;
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
            let _ = CloseHandle(h);
            (alive && ok).then(|| String::from_utf16_lossy(&buf[..len as usize]))
        }
    }

    /// Nom affiché par Windows pour ce programme (« Google Chrome » pour chrome.exe).
    pub fn file_description(path: &str) -> Option<String> {
        unsafe {
            let file = HSTRING::from(path);
            let size = GetFileVersionInfoSizeW(&file, None);
            if size == 0 {
                return None;
            }
            let mut data = vec![0u8; size as usize];
            GetFileVersionInfoW(&file, 0, size, data.as_mut_ptr() as *mut _).ok()?;
            let query = |key: &str| -> Option<(*const u16, u32)> {
                let key = HSTRING::from(key);
                let mut ptr = std::ptr::null_mut();
                let mut len = 0u32;
                (VerQueryValueW(data.as_ptr() as *const _, PCWSTR(key.as_ptr()), &mut ptr, &mut len).as_bool() && !ptr.is_null() && len > 0)
                    .then_some((ptr as *const u16, len))
            };
            let (lang, bytes) = query("\\VarFileInfo\\Translation")?;
            if bytes < 4 {
                return None;
            }
            let (language, codepage) = (lang.read_unaligned(), lang.add(1).read_unaligned());
            let (text, len) = query(&format!("\\StringFileInfo\\{language:04x}{codepage:04x}\\FileDescription"))?;
            let text: Vec<u16> = (0..len as usize).map(|i| text.add(i).read_unaligned()).take_while(|c| *c != 0).collect();
            let text = String::from_utf16_lossy(&text).trim().to_string();
            (!text.is_empty()).then_some(text)
        }
    }

    /// Fenêtres principales visibles, comme dans la barre des tâches.
    fn app_windows() -> Vec<(HWND, u32)> {
        unsafe extern "system" fn each(hwnd: HWND, out: LPARAM) -> BOOL {
            let out = &mut *(out.0 as *mut Vec<(HWND, u32)>);
            if IsWindowVisible(hwnd).as_bool()
                && GetWindowTextLengthW(hwnd) > 0
                && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == 0
            {
                // Les applications suspendues gardent une fenêtre « visible » mais masquée par Windows.
                let mut cloaked = 0u32;
                let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
                if cloaked == 0 {
                    out.push((hwnd, window_pid(hwnd)));
                }
            }
            TRUE
        }
        let mut out: Vec<(HWND, u32)> = vec![];
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(&mut out as *mut _ as isize));
        }
        out
    }

    /// Les mêmes, de la plus en avant à la plus en arrière. Le bureau n'en est pas une.
    pub fn list_windows() -> Vec<Win> {
        app_windows()
            .into_iter()
            .filter(|(h, _)| {
                let mut buf = [0u16; 64];
                let n = unsafe { GetClassNameW(*h, &mut buf) }.max(0) as usize;
                !matches!(String::from_utf16_lossy(&buf[..n]).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd")
            })
            .map(|(h, pid)| Win { hwnd: h.0 as isize, pid, title: window_title(h) })
            .collect()
    }

    /// Range ou montre une fenêtre.
    pub fn place(hwnd: isize, what: Move) -> bool {
        let w = HWND(hwnd as *mut _);
        unsafe {
            if !IsWindow(w).as_bool() {
                return false;
            }
            match what {
                Move::Hide => {
                    let _ = ShowWindowAsync(w, SW_MINIMIZE);
                }
                Move::Full => {
                    let _ = ShowWindowAsync(w, SW_MAXIMIZE);
                    bring(w);
                }
                Move::Front => bring(w),
                Move::Left | Move::Right => {
                    let _ = ShowWindow(w, SW_RESTORE);
                    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
                    if !GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut info).as_bool() {
                        return false;
                    }
                    let m = info.rcWork;
                    let half = (m.right - m.left) / 2;
                    let x = if what == Move::Left { m.left } else { m.left + half };
                    // La bordure invisible des fenêtres laisserait un jour au milieu et en bas.
                    let (mut outer, inner) = (RECT::default(), frame(w).unwrap_or_default());
                    let _ = GetWindowRect(w, &mut outer);
                    let (l, r, b) = (inner.left - outer.left, outer.right - inner.right, outer.bottom - inner.bottom);
                    let _ = SetWindowPos(w, HWND_TOP, x - l, m.top, half + l + r, m.bottom - m.top + b, SWP_SHOWWINDOW);
                    bring(w);
                }
                Move::Close => {
                    let _ = PostMessageW(w, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
        }
        true
    }

    /// Met une fenêtre devant. Windows le refuse à un programme d'arrière-plan : on passe alors par son Alt + Tab.
    unsafe fn bring(w: HWND) {
        if IsIconic(w).as_bool() {
            let _ = ShowWindow(w, SW_RESTORE);
        }
        let _ = SetForegroundWindow(w);
        if GetForegroundWindow() != w {
            SwitchToThisWindow(w, TRUE);
        }
    }

    /// Bouton principal de la souris enfoncé, dans n'importe quelle fenêtre.
    pub fn is_mouse_down() -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
        unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000 != 0 }
    }

    /// Depuis combien de temps personne n'a touché ni clavier ni souris.
    pub fn idle() -> std::time::Duration {
        use windows::Win32::System::SystemInformation::GetTickCount;
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
        let mut i = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        let ms = unsafe { if GetLastInputInfo(&mut i).as_bool() { GetTickCount().wrapping_sub(i.dwTime) } else { 0 } };
        std::time::Duration::from_millis(ms as u64)
    }

    /// Réduit toutes les fenêtres, comme Windows + D, ou les remet.
    pub fn show_desktop(on: bool) -> bool {
        const MINIMIZE_ALL: usize = 419;
        const UNDO_ALL: usize = 416;
        unsafe { FindWindowW(windows::core::w!("Shell_TrayWnd"), None).ok().is_some_and(|t| PostMessageW(t, WM_COMMAND, WPARAM(if on { MINIMIZE_ALL } else { UNDO_ALL }), LPARAM(0)).is_ok()) }
    }

    pub fn windowed_pids() -> HashSet<u32> {
        app_windows().into_iter().map(|(_, pid)| pid).collect()
    }

    /// Demande poliment la fermeture, comme un clic sur la croix. Renvoie le nombre de fenêtres prévenues.
    pub fn close_windows(pids: &HashSet<u32>) -> usize {
        app_windows()
            .into_iter()
            .filter(|(hwnd, pid)| pids.contains(pid) && unsafe { PostMessageW(*hwnd, WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_ok())
            .count()
    }
}

#[cfg(not(windows))]
pub use stub::*;

#[cfg(not(windows))]
mod stub {
    use super::{Fullscreen, Win};
    use std::collections::HashSet;

    pub fn yield_cpu(_on: bool) {}
    pub fn foreground_pid() -> Option<u32> {
        None
    }
    pub fn fullscreen_foreground() -> Option<Fullscreen> {
        None
    }
    pub fn process_path(_pid: u32) -> Option<String> {
        None
    }
    pub fn file_description(_path: &str) -> Option<String> {
        None
    }
    pub fn idle() -> std::time::Duration {
        Default::default()
    }
    pub fn is_mouse_down() -> bool {
        false
    }
    pub fn list_windows() -> Vec<Win> {
        vec![]
    }
    pub fn place(_: isize, _: crate::pc::Move) -> bool {
        false
    }
    pub fn show_desktop(_: bool) -> bool {
        false
    }
    pub fn windowed_pids() -> HashSet<u32> {
        HashSet::new()
    }
    pub fn close_windows(_pids: &HashSet<u32>) -> usize {
        0
    }
}

/// Nom du fichier sans dossier ni « .exe ».
pub fn file_stem(path: &str) -> &str {
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
    match file.len().checked_sub(4) {
        Some(cut) if file.is_char_boundary(cut) && file[cut..].eq_ignore_ascii_case(".exe") => &file[..cut],
        _ => file,
    }
}

/// Programme livré avec Windows (dossier Windows).
pub fn is_windows_component(path: &str) -> bool {
    let p = path.to_lowercase();
    p.get(1..).map(|r| r.starts_with(":\\windows\\")).unwrap_or(false)
}
