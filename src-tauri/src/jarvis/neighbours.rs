//! GlassDesk et Écho : les deux autres applications de la maison. Pulse leur passe un ordre par un
//! petit message de Windows, elles répondent si c'est fait. Rien ne passe par internet.
use super::orders::Glass;
use crate::error::{AppError, AppResult};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum App {
    GlassDesk,
    Echo,
}

impl App {
    pub fn name(self) -> &'static str {
        match self {
            App::GlassDesk => "GlassDesk",
            App::Echo => "Écho",
        }
    }
    /// Fenêtre invisible de l'application, celle qui porte son icône.
    #[cfg(windows)]
    fn class(self) -> &'static str {
        match self {
            App::GlassDesk => "GlassDeskZone",
            App::Echo => "EchoZone",
        }
    }
}

/// Signature des ordres, la même des deux côtés.
#[cfg_attr(not(windows), allow(dead_code))]
const ORDERS: usize = 0x4A52_5631;

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq)]
enum Reply {
    Done,
    /// Elle ne connaît pas ce nom.
    Unknown,
    /// Compris, mais impossible pour l'instant.
    Unable,
    /// Version trop ancienne pour recevoir des ordres.
    Old,
    Closed,
}

#[cfg(windows)]
fn send(to: App, order: &str) -> Reply {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_COPYDATA};
    unsafe {
        let class = HSTRING::from(to.class());
        let Ok(w) = FindWindowW(&class, PCWSTR::null()) else { return Reply::Closed };
        let data = COPYDATASTRUCT { dwData: ORDERS, cbData: order.len() as u32, lpData: order.as_ptr() as *mut _ };
        let mut answer = 0usize;
        if SendMessageTimeoutW(w, WM_COPYDATA, WPARAM(0), LPARAM(&data as *const _ as isize), SMTO_ABORTIFHUNG, 4000, Some(&mut answer)).0 == 0 {
            return Reply::Unable;
        }
        match answer {
            1 => Reply::Done,
            2 => Reply::Unknown,
            3 => Reply::Unable,
            _ => Reply::Old,
        }
    }
}

#[cfg(not(windows))]
fn send(_: App, _: &str) -> Reply {
    Reply::Closed
}

fn explain(app: App, r: Reply, what: &str) -> AppResult<()> {
    let n = app.name();
    Err(AppError::msg(match r {
        Reply::Done => return Ok(()),
        Reply::Unknown if what.is_empty() => format!("{n} ne connaît pas cet ordre."),
        Reply::Unknown => format!("{n} n'a pas « {what} »."),
        Reply::Unable => format!("{n} n'y arrive pas pour l'instant."),
        Reply::Old => format!("Il me faut une version plus récente de {n}."),
        Reply::Closed => format!("{n} n'est pas ouvert."),
    }))
}

/// Une ligne pour l'ordre, une autre pour le nom s'il y en a un.
fn line(g: &Glass) -> (String, String) {
    match g {
        Glass::Paper(n) => (format!("fond\n{n}"), n.clone()),
        Glass::NextPaper => ("fond-suivant".into(), String::new()),
        Glass::Freeze(on) => (format!("pause\n{}", u8::from(*on)), String::new()),
        Glass::ScreenSaver => ("veille".into(), String::new()),
        Glass::Bar(look) => (format!("barre\n{look}"), String::new()),
    }
}

pub fn glass(g: &Glass) -> AppResult<()> {
    let (order, name) = line(g);
    explain(App::GlassDesk, send(App::GlassDesk, &order), &name)
}

/// Remet GlassDesk comme avant le dernier ordre.
pub fn glass_back() -> AppResult<()> {
    explain(App::GlassDesk, send(App::GlassDesk, "retour"), "")
}

pub fn echo(on: bool) -> AppResult<()> {
    explain(App::Echo, send(App::Echo, if on { "connecter" } else { "arreter" }), "")
}
