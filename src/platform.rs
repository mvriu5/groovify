//! Alles, was sich zwischen Windows und macOS unterscheidet.

use std::path::Path;

use anyhow::Result;
use gpui::{Div, Modifiers};

pub use os::*;

/// Strg unter Windows, ⌘ auf dem Mac.
pub fn main_key(modifiers: &Modifiers) -> bool {
    if cfg!(target_os = "macos") { modifiers.platform } else { modifiers.control }
}

/// Ersetzt ein Programm. Eine gerade beendete Version ist unter Windows noch kurz gesperrt.
fn install(program: &[u8], exe: &Path) -> Result<()> {
    if let Some(folder) = exe.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let new = exe.with_extension("new");
    std::fs::write(&new, program)?;
    make_executable(&new)?;
    for _ in 0..20 {
        if std::fs::rename(&new, exe).is_ok() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Ok(std::fs::rename(&new, exe)?)
}

#[cfg(windows)]
mod os {
    use std::{
        ffi::c_void,
        io::{Cursor, Read},
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        path::Path,
    };

    use anyhow::{Context as _, Result};
    use gpui::{Div, InteractiveElement, WindowControlArea};
    use tokio::process::{Child, Command};
    use windows::Win32::{
        Foundation::HANDLE,
        System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
        },
    };

    pub const UI_FONT: &str = "Segoe UI Variable Text";
    pub const DISPLAY_FONT: &str = "Segoe UI Variable Display";
    pub const MAIN_KEY: &str = "Strg";
    pub const FULLSCREEN_KEY: &str = "F11";
    pub const COMPUTER: &str = "PC";
    pub const THIS_COMPUTER: &str = "Dieser PC";
    pub const SOLOIST_EXE: &str = "soloist.exe";
    pub const SOLOIST_DOWNLOAD: &str =
        "https://soloist-builds.spotifycdn.com/soloist_release_windows_x86_64.zip";

    pub fn open_browser(url: &str) -> std::io::Result<()> {
        // rundll32 statt `cmd /c start`, weil cmd die & in der Adresse auswerten würde.
        std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn().map(drop)
    }

    /// Stunde der Ortszeit. Die Standardbibliothek kennt nur UTC.
    pub fn local_hour() -> u16 {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            /// Füllt eine SYSTEMTIME: Jahr, Monat, Wochentag, Tag, Stunde, Minute, Sekunde, Millisekunde.
            fn GetLocalTime(time: *mut [u16; 8]);
        }
        let mut time = [0u16; 8];
        // SAFETY: SYSTEMTIME besteht aus genau acht u16, der Zeiger gilt für die Dauer des Aufrufs.
        unsafe { GetLocalTime(&mut time) };
        time[4]
    }

    /// Das System zählt mit, jedes Ausblenden braucht genau ein Einblenden.
    pub fn show_cursor(show: bool) {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn ShowCursor(show: i32) -> i32;
        }
        // SAFETY: Die Funktion hat keine Voraussetzungen.
        unsafe { ShowCursor(show.into()) };
    }

    /// Macht aus dem Element einen Griff zum Verschieben des Fensters.
    pub fn drag_area(area: Div) -> Div {
        area.window_control_area(WindowControlArea::Drag)
    }

    /// Ohne Konsolenfenster starten.
    pub fn prepare(command: &mut Command) {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }

    /// Bindet das Programm samt Hilfsprozess an Groovify: Schließt sich der Job, enden beide,
    /// auch wenn Groovify abstürzt.
    pub fn contain(child: &Child) -> Result<OwnedHandle> {
        let process = child.raw_handle().context("Soloist wurde sofort beendet.")?;
        // SAFETY: Beide Handles sind gültig, `job` gehört ab hier dem `OwnedHandle`.
        unsafe {
            let job = OwnedHandle::from_raw_handle(CreateJobObjectW(None, None)?.0);
            let handle = HANDLE(job.as_raw_handle());
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const c_void,
                size_of_val(&limits) as u32,
            )?;
            AssignProcessToJobObject(handle, HANDLE(process))?;
            Ok(job)
        }
    }

    pub fn unpack(archive: &[u8], exe: &Path) -> Result<()> {
        let mut archive = zip::ZipArchive::new(Cursor::new(archive))?;
        let mut program = Vec::new();
        archive.by_name(SOLOIST_EXE)?.read_to_end(&mut program)?;
        super::install(&program, exe)
    }

    pub fn make_executable(_: &Path) -> Result<()> {
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod os {
    use std::{
        os::unix::fs::PermissionsExt,
        path::Path,
        process::{ChildStdin, Stdio},
    };

    use anyhow::{Context as _, Result, ensure};
    use gpui::{Div, InteractiveElement, MouseButton};
    use tokio::process::{Child, Command};

    pub const UI_FONT: &str = ".SystemUIFont";
    pub const DISPLAY_FONT: &str = ".SystemUIFont";
    pub const MAIN_KEY: &str = "⌘";
    /// F11 zeigt auf dem Mac den Schreibtisch.
    pub const FULLSCREEN_KEY: &str = "F";
    pub const COMPUTER: &str = "Mac";
    pub const THIS_COMPUTER: &str = "Dieser Mac";
    pub const SOLOIST_EXE: &str = "soloist";
    pub const SOLOIST_DOWNLOAD: &str =
        "https://soloist-builds.spotifycdn.com/soloist_release_osx_arm64.tar.gz";

    pub fn open_browser(url: &str) -> std::io::Result<()> {
        std::process::Command::new("/usr/bin/open").arg(url).spawn().map(drop)
    }

    /// Stunde der Ortszeit. Die Standardbibliothek kennt nur UTC.
    pub fn local_hour() -> u16 {
        // SAFETY: `tm` darf aus Nullen bestehen, beide Zeiger gelten für die Dauer des Aufrufs.
        unsafe {
            let now = libc::time(std::ptr::null_mut());
            let mut time: libc::tm = std::mem::zeroed();
            libc::localtime_r(&now, &mut time);
            time.tm_hour as u16
        }
    }

    /// Das System zählt mit, jedes Ausblenden braucht genau ein Einblenden.
    pub fn show_cursor(show: bool) {
        #[link(name = "CoreGraphics", kind = "framework")]
        unsafe extern "C" {
            fn CGMainDisplayID() -> u32;
            fn CGDisplayHideCursor(display: u32) -> i32;
            fn CGDisplayShowCursor(display: u32) -> i32;
        }
        // SAFETY: Die Funktionen haben keine Voraussetzungen.
        unsafe {
            let display = CGMainDisplayID();
            if show { CGDisplayShowCursor(display) } else { CGDisplayHideCursor(display) };
        }
    }

    /// Macht aus dem Element einen Griff zum Verschieben des Fensters.
    pub fn drag_area(area: Div) -> Div {
        area.on_mouse_down(MouseButton::Left, |event, window, _| {
            if event.click_count == 2 { window.titlebar_double_click() } else { window.start_window_move() }
        })
    }

    /// Eigene Prozessgruppe, damit sich Hilfsprozesse mit beenden lassen.
    pub fn prepare(command: &mut Command) {
        command.process_group(0);
    }

    /// Beendet beim Verwerfen die ganze Gruppe.
    pub struct Group {
        input: Option<ChildStdin>,
        watcher: std::process::Child,
    }

    /// Bindet das Programm samt Hilfsprozess an Groovify. Der Wächter wartet auf das Ende seiner
    /// Eingabe. Die schließt sich auch, wenn Groovify abstürzt.
    pub fn contain(child: &Child) -> Result<Group> {
        use std::os::unix::process::CommandExt;
        let group = child.id().context("Soloist wurde sofort beendet.")?;
        let mut watcher = std::process::Command::new("/bin/sh")
            .args(["-c", "cat >/dev/null; kill -9 -- \"-$0\"", &group.to_string()])
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Group { input: watcher.stdin.take(), watcher })
    }

    impl Drop for Group {
        fn drop(&mut self) {
            drop(self.input.take());
            let _ = self.watcher.wait();
        }
    }

    pub fn unpack(archive: &[u8], exe: &Path) -> Result<()> {
        let folder = exe.parent().context("Kein Ordner")?;
        std::fs::create_dir_all(folder)?;
        let file = folder.join("soloist.tar.gz");
        std::fs::write(&file, archive)?;
        // `-O` schreibt nichts auf die Platte, das Archiv bestimmt also keine Pfade.
        let output = std::process::Command::new("/usr/bin/tar").arg("-xzOf").arg(&file).arg(SOLOIST_EXE).output();
        let _ = std::fs::remove_file(&file);
        let output = output?;
        ensure!(output.status.success() && !output.stdout.is_empty(), "Archiv beschädigt");
        super::install(&output.stdout, exe)
    }

    pub fn make_executable(file: &Path) -> Result<()> {
        Ok(std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755))?)
    }
}

/// Höhe der Leiste über der Seitenleiste. Auf dem Mac liegen dort die Fensterknöpfe.
pub const TOP_BAR: f32 = if cfg!(target_os = "macos") { 36. } else { 16. };

/// Griff über der Seitenleiste.
pub fn top_bar(area: Div) -> Div {
    use gpui::Styled;
    drag_area(area.h(gpui::px(TOP_BAR)).w_full().flex_none())
}
