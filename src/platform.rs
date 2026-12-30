//! Platform differences between Windows and macOS.

use std::path::Path;

use anyhow::Result;
use gpui::{Div, Modifiers};

pub use os::*;

/// Ctrl on Windows, ⌘ on macOS.
pub fn main_key(modifiers: &Modifiers) -> bool {
    if cfg!(target_os = "macos") { modifiers.platform } else { modifiers.control }
}

/// Replace an executable. Windows may briefly lock it after exit.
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
    use mdns_sd::{ServiceDaemon, ServiceInfo};
    use windows::Win32::{
        Foundation::HANDLE,
        NetworkManagement::IpHelper::{GetExtendedTcpTable, TCP_TABLE_OWNER_PID_LISTENER},
        Networking::WinSock::AF_INET,
        System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicProcessIdList,
            JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
        },
    };

    pub const UI_FONT: &str = "Segoe UI Variable Text";
    pub const DISPLAY_FONT: &str = "Segoe UI Variable Display";
    pub const MAIN_KEY: &str = "Ctrl";
    pub const FULLSCREEN_KEY: &str = "F11";
    pub const COMPUTER: &str = "PC";
    pub const THIS_COMPUTER: &str = "This PC";
    pub const SOLOIST_EXE: &str = "soloist.exe";
    pub const SOLOIST_DOWNLOAD: &str =
        "https://soloist-builds.spotifycdn.com/soloist_release_windows_x86_64.zip";

    pub fn open_browser(url: &str) -> std::io::Result<()> {
        // Use rundll32 because `cmd /c start` would interpret ampersands in URLs.
        std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn().map(drop)
    }

    /// Local hour. The standard library only provides UTC.
    pub fn local_hour() -> u16 {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            /// Fill SYSTEMTIME with year, month, weekday, day, hour, minute, second and milliseconds.
            fn GetLocalTime(time: *mut [u16; 8]);
        }
        let mut time = [0u16; 8];
        // SAFETY: SYSTEMTIME contains exactly eight u16 values and the pointer stays valid throughout the
        // call.
        unsafe { GetLocalTime(&mut time) };
        time[4]
    }

    /// The system counts calls. Match each hide with exactly one show.
    pub fn show_cursor(show: bool) {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn ShowCursor(show: i32) -> i32;
        }
        // SAFETY: This function has no preconditions.
        unsafe { ShowCursor(show.into()) };
    }

    /// Make the element a window drag handle.
    pub fn drag_area(area: Div) -> Div {
        area.window_control_area(WindowControlArea::Drag)
    }

    /// Launch without a console window.
    pub fn prepare(command: &mut Command) {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }

    pub type Job = OwnedHandle;

    /// Tie the program and helper to Groovify. Closing the job terminates both even if Groovify crashes.
    pub fn contain(child: &Child) -> Result<OwnedHandle> {
        let process = child.raw_handle().context("Soloist exited immediately.")?;
        // SAFETY: Both handles are valid and `OwnedHandle` now owns `job`.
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

    /// Advertise Soloist for pairing until dropped. Windows discovery is silent on some machines.
    pub struct Announcement {
        daemon: ServiceDaemon,
        name: String,
    }

    impl Announcement {
        /// `None` until Soloist starts listening.
        pub fn start(job: &OwnedHandle, id: &str) -> Option<Self> {
            let port = connect_port(job)?;
            let id: String = id.chars().filter(char::is_ascii_alphanumeric).take(12).collect();
            let instance = format!("groovify-{id}");
            let host = format!("{instance}.local.");
            let details = [("VERSION", "1.0"), ("CPath", "/zc")];
            let service = ServiceInfo::new("_spotify-connect._tcp.local.", &instance, &host, "", port, &details[..]);
            let service = service.ok()?.enable_addr_auto();
            let name = service.get_fullname().to_string();
            let daemon = ServiceDaemon::new().ok()?;
            daemon.register(service).ok()?;
            Some(Self { daemon, name })
        }
    }

    impl Drop for Announcement {
        fn drop(&mut self) {
            let _ = self.daemon.unregister(&self.name);
            let _ = self.daemon.shutdown();
        }
    }

    /// The pairing port is Soloist’s only externally reachable port.
    pub fn connect_port(job: &OwnedHandle) -> Option<u16> {
        let processes = processes(job);
        let mut size = 0;
        let class = TCP_TABLE_OWNER_PID_LISTENER;
        // SAFETY: Without a buffer the call only reports the required size.
        unsafe { GetExtendedTcpTable(None, &mut size, false, AF_INET.0.into(), class, 0) };
        // Allow room for new connections and use u32 for alignment.
        let mut table = vec![0u32; size as usize / 4 + 256];
        size = (table.len() * 4) as u32;
        // SAFETY: The buffer holds `size` bytes.
        let error =
            unsafe { GetExtendedTcpTable(Some(table.as_mut_ptr().cast()), &mut size, false, AF_INET.0.into(), class, 0) };
        if error != 0 {
            return None;
        }
        // Count followed by rows of state, local address and port, remote address and port, and process ID.
        let rows = table[1..].chunks_exact(6).take(table[0] as usize);
        rows.filter(|row| row[1] == 0 && processes.contains(&row[5])).map(|row| u16::from_be(row[2] as u16)).next()
    }

    fn processes(job: &OwnedHandle) -> Vec<u32> {
        #[repr(C)]
        struct List {
            assigned: u32,
            listed: u32,
            ids: [usize; 32],
        }
        let mut list = List { assigned: 0, listed: 0, ids: [0; 32] };
        // SAFETY: `List` matches JOBOBJECT_BASIC_PROCESS_ID_LIST with room for 32 entries.
        let result = unsafe {
            QueryInformationJobObject(
                Some(HANDLE(job.as_raw_handle())),
                JobObjectBasicProcessIdList,
                &mut list as *mut _ as *mut c_void,
                size_of::<List>() as u32,
                None,
            )
        };
        if result.is_err() {
            return Vec::new();
        }
        list.ids.iter().take(list.listed as usize).map(|id| *id as u32).collect()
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
    /// F11 shows the desktop on macOS.
    pub const FULLSCREEN_KEY: &str = "F";
    pub const COMPUTER: &str = "Mac";
    pub const THIS_COMPUTER: &str = "This Mac";
    pub const SOLOIST_EXE: &str = "soloist";
    pub const SOLOIST_DOWNLOAD: &str =
        "https://soloist-builds.spotifycdn.com/soloist_release_osx_arm64.tar.gz";

    pub fn open_browser(url: &str) -> std::io::Result<()> {
        std::process::Command::new("/usr/bin/open").arg(url).spawn().map(drop)
    }

    /// Local hour. The standard library only provides UTC.
    pub fn local_hour() -> u16 {
        // SAFETY: A zeroed `tm` is valid and both pointers live throughout the call.
        unsafe {
            let now = libc::time(std::ptr::null_mut());
            let mut time: libc::tm = std::mem::zeroed();
            libc::localtime_r(&now, &mut time);
            time.tm_hour as u16
        }
    }

    /// The system counts calls. Match each hide with exactly one show.
    pub fn show_cursor(show: bool) {
        #[link(name = "CoreGraphics", kind = "framework")]
        unsafe extern "C" {
            fn CGMainDisplayID() -> u32;
            fn CGDisplayHideCursor(display: u32) -> i32;
            fn CGDisplayShowCursor(display: u32) -> i32;
        }
        // SAFETY: These functions have no preconditions.
        unsafe {
            let display = CGMainDisplayID();
            if show { CGDisplayShowCursor(display) } else { CGDisplayHideCursor(display) };
        }
    }

    /// Make the element a window drag handle.
    pub fn drag_area(area: Div) -> Div {
        area.on_mouse_down(MouseButton::Left, |event, window, _| {
            if event.click_count == 2 { window.titlebar_double_click() } else { window.start_window_move() }
        })
    }

    /// Create a separate process group so helpers can be terminated together.
    pub fn prepare(command: &mut Command) {
        command.process_group(0);
    }

    /// Soloist advertises itself on macOS.
    pub struct Announcement;

    impl Announcement {
        pub fn start(_: &Group, _: &str) -> Option<Self> {
            Some(Self)
        }
    }

    pub type Job = Group;

    /// Terminate the entire group on drop.
    pub struct Group {
        input: Option<ChildStdin>,
        watcher: std::process::Child,
    }

    /// Tie the program and helper to Groovify. The watchdog waits for EOF, which also occurs if Groovify
    /// crashes.
    pub fn contain(child: &Child) -> Result<Group> {
        use std::os::unix::process::CommandExt;
        let group = child.id().context("Soloist exited immediately.")?;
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
        let folder = exe.parent().context("No directory")?;
        std::fs::create_dir_all(folder)?;
        let file = folder.join("soloist.tar.gz");
        std::fs::write(&file, archive)?;
        // `-O` avoids disk writes so archive entries cannot choose output paths.
        let output = std::process::Command::new("/usr/bin/tar").arg("-xzOf").arg(&file).arg(SOLOIST_EXE).output();
        let _ = std::fs::remove_file(&file);
        let output = output?;
        ensure!(output.status.success() && !output.stdout.is_empty(), "Corrupt archive");
        super::install(&output.stdout, exe)
    }

    pub fn make_executable(file: &Path) -> Result<()> {
        Ok(std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755))?)
    }
}

/// Height above the sidebar, including the window controls on macOS.
pub const TOP_BAR: f32 = if cfg!(target_os = "macos") { 36. } else { 16. };

/// Drag handle above the sidebar.
pub fn top_bar(area: Div) -> Div {
    use gpui::Styled;
    drag_area(area.h(gpui::px(TOP_BAR)).w_full().flex_none())
}
