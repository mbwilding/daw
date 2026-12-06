//! Make the system open `.daw` files with this executable, with its icon, for the current
//! user only, so it needs no admin. Windows writes HKCU\Software\Classes and points the icon at
//! the icon resource inside the exe. Linux writes the XDG mime type, desktop entry and icons
//! under ~/.local/share. macOS only does this for an app bundle, which this isn't.

use std::path::PathBuf;
use std::sync::OnceLock;

pub const EXTENSION: &str = daw_core::file::EXTENSION;
#[cfg(any(windows, test))]
const PROG_ID: &str = "daw.project";

static ICON: OnceLock<&'static [u8]> = OnceLock::new();

/// The app icon as a PNG, for systems that want an image file rather than the exe.
pub fn set_icon_png(png: &'static [u8]) {
    let _ = ICON.set(png);
}

/// This program as the system should start it: the AppImage itself when running from one, as
/// its own binary sits in a mount that goes when it quits.
fn exe() -> Result<PathBuf, String> {
    if cfg!(target_os = "linux")
        && let Some(image) = std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|p| p.is_file())
    {
        return Ok(image);
    }
    std::env::current_exe().map_err(|e| format!("can't find this program: {e}"))
}

#[cfg(any(windows, test))]
fn open_command(exe: &std::path::Path) -> String {
    format!("\"{}\" \"%1\"", exe.display())
}

/// Whether `.daw` files open with this executable now.
pub fn registered() -> bool {
    exe().is_ok_and(|e| sys::registered(&e))
}

/// Open `.daw` files with this executable. `Ok(false)` when they already did.
pub fn register() -> Result<bool, String> {
    let exe = exe()?;
    if sys::registered(&exe) {
        return Ok(false);
    }
    sys::register(&exe)?;
    log::info!("registered .{EXTENSION} files to open with {}", exe.display());
    Ok(true)
}

/// Stop `.daw` files opening with this app, leaving any other app's claim alone.
pub fn unregister() -> Result<(), String> {
    sys::unregister()
}

/// At startup: claim `.daw` files unless the settings say not to, off the UI thread.
pub fn auto() {
    let settings = crate::dirs::settings().map(|p| daw_core::Settings::load(&p)).unwrap_or_default();
    if settings.leave_daw_files {
        return;
    }
    std::thread::Builder::new()
        .name("daw-filetype".into())
        .spawn(|| {
            if let Err(e) = register() {
                log::warn!("couldn't register .{EXTENSION} files: {e}");
            }
        })
        .ok();
}

#[cfg(windows)]
mod sys {
    use super::{EXTENSION, PROG_ID, open_command};
    use std::path::Path;
    use windows_sys::Win32::System::Registry::*;
    use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn classes(sub: &str) -> String {
        if sub.is_empty() { "Software\\Classes".into() } else { format!("Software\\Classes\\{sub}") }
    }

    fn set(key: &str, name: Option<&str>, value: &str) -> Result<(), String> {
        let (path, name, data) = (wide(&classes(key)), name.map(wide), wide(value));
        unsafe {
            let mut h: HKEY = std::ptr::null_mut();
            let r = RegCreateKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, std::ptr::null(), REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, std::ptr::null(), &mut h, std::ptr::null_mut());
            if r != 0 {
                return Err(format!("can't write HKCU\\{}: error {r}", classes(key)));
            }
            let r = RegSetValueExW(h, name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()), 0, REG_SZ, data.as_ptr().cast(), (data.len() * 2) as u32);
            RegCloseKey(h);
            if r != 0 {
                return Err(format!("can't write HKCU\\{}: error {r}", classes(key)));
            }
        }
        Ok(())
    }

    fn get(key: &str, name: Option<&str>) -> Option<String> {
        let (path, name) = (wide(&classes(key)), name.map(wide));
        let mut buf = vec![0u16; 1024];
        let mut len = (buf.len() * 2) as u32;
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, path.as_ptr(), name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut len) };
        (r == 0).then(|| String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)]))
    }

    fn changed() {
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) };
    }

    fn icon(exe: &Path) -> String {
        format!("{},0", exe.display())
    }

    pub fn registered(exe: &Path) -> bool {
        let ext = format!(".{EXTENSION}");
        get(&ext, None).as_deref() == Some(PROG_ID) && get(&format!("{PROG_ID}\\shell\\open\\command"), None) == Some(open_command(exe)) && get(&format!("{PROG_ID}\\DefaultIcon"), None) == Some(icon(exe))
    }

    pub fn register(exe: &Path) -> Result<(), String> {
        let ext = format!(".{EXTENSION}");
        set(PROG_ID, None, "daw project")?;
        set(&format!("{PROG_ID}\\DefaultIcon"), None, &icon(exe))?;
        set(&format!("{PROG_ID}\\shell\\open\\command"), None, &open_command(exe))?;
        set(&ext, None, PROG_ID)?;
        set(&ext, Some("Content Type"), "application/x-daw-project")?;
        set(&format!("{ext}\\OpenWithProgids"), Some(PROG_ID), "")?;
        changed();
        Ok(())
    }

    pub fn unregister() -> Result<(), String> {
        let ext = format!(".{EXTENSION}");
        unsafe {
            let ours = wide(&classes(PROG_ID));
            RegDeleteTreeW(HKEY_CURRENT_USER, ours.as_ptr());
            if get(&ext, None).as_deref() == Some(PROG_ID) {
                let e = wide(&classes(&ext));
                RegDeleteTreeW(HKEY_CURRENT_USER, e.as_ptr());
            } else {
                let with = wide(&classes(&format!("{ext}\\OpenWithProgids")));
                let id = wide(PROG_ID);
                RegDeleteKeyValueW(HKEY_CURRENT_USER, with.as_ptr(), id.as_ptr());
            }
        }
        changed();
        Ok(())
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod sys {
    use super::{EXTENSION, ICON};
    use std::path::{Path, PathBuf};

    const MIME: &str = "application/x-daw-project";
    const DESKTOP: &str = "daw.desktop";

    fn share() -> Option<PathBuf> {
        std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
    }

    fn desktop(exe: &Path) -> String {
        format!("[Desktop Entry]\nType=Application\nName=daw\nComment=Digital audio workstation\nExec=\"{}\" %f\nIcon=daw\nTerminal=false\nCategories=AudioVideo;Audio;\nMimeType={MIME};\n", exe.display())
    }

    fn mime() -> String {
        format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<mime-info xmlns=\"http://www.freedesktop.org/standards/shared-mime-info\">\n  <mime-type type=\"{MIME}\">\n    <comment>daw project</comment>\n    <icon name=\"daw\"/>\n    <glob pattern=\"*.{EXTENSION}\"/>\n  </mime-type>\n</mime-info>\n")
    }

    fn run(cmd: &str, args: &[&std::ffi::OsStr]) {
        let _ = std::process::Command::new(cmd).args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
    }

    pub fn registered(exe: &Path) -> bool {
        share().is_some_and(|s| std::fs::read_to_string(s.join("applications").join(DESKTOP)).is_ok_and(|t| t == desktop(exe)) && s.join("mime/packages/daw.xml").exists())
    }

    pub fn register(exe: &Path) -> Result<(), String> {
        let share = share().ok_or("no home folder")?;
        let write = |p: PathBuf, data: &[u8]| -> Result<(), String> {
            if let Some(d) = p.parent() {
                std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
            }
            std::fs::write(&p, data).map_err(|e| format!("{}: {e}", p.display()))
        };
        if let Some(png) = ICON.get() {
            write(share.join("icons/hicolor/256x256/apps/daw.png"), png)?;
            write(share.join("icons/hicolor/256x256/mimetypes/application-x-daw-project.png"), png)?;
        }
        write(share.join("mime/packages/daw.xml"), mime().as_bytes())?;
        write(share.join("applications").join(DESKTOP), desktop(exe).as_bytes())?;
        run("update-mime-database", &[share.join("mime").as_os_str()]);
        run("update-desktop-database", &[share.join("applications").as_os_str()]);
        run("xdg-mime", &["default".as_ref(), DESKTOP.as_ref(), MIME.as_ref()]);
        Ok(())
    }

    pub fn unregister() -> Result<(), String> {
        let share = share().ok_or("no home folder")?;
        for p in ["applications/daw.desktop", "mime/packages/daw.xml", "icons/hicolor/256x256/mimetypes/application-x-daw-project.png"] {
            let _ = std::fs::remove_file(share.join(p));
        }
        run("update-mime-database", &[share.join("mime").as_os_str()]);
        run("update-desktop-database", &[share.join("applications").as_os_str()]);
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod sys {
    use std::path::Path;

    pub fn registered(_: &Path) -> bool {
        false
    }

    pub fn register(_: &Path) -> Result<(), String> {
        Err("macOS only opens files with an app bundle, and this is a bare program".into())
    }

    pub fn unregister() -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_open_command_quotes_the_program_and_the_file() {
        assert_eq!(super::open_command(std::path::Path::new("C:\\Program Files\\daw\\daw.exe")), "\"C:\\Program Files\\daw\\daw.exe\" \"%1\"");
        assert_eq!(super::PROG_ID, "daw.project");
    }
}
