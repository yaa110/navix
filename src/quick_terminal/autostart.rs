#[cfg(target_os = "linux")]
use std::env;
use std::{
    fs, io,
    path::{Path, PathBuf},
    process,
};

use directories::BaseDirs;

use crate::quick_terminal::paths::QuickPaths;

pub const LABEL: &str = "run.navix.quick-terminal";

pub fn autostart_path() -> Option<PathBuf> {
    platform_autostart_path()
}

#[cfg(target_os = "macos")]
fn platform_autostart_path() -> Option<PathBuf> {
    BaseDirs::new().map(|dirs| {
        dirs.home_dir()
            .join("Library/LaunchAgents")
            .join(format!("{LABEL}.plist"))
    })
}

#[cfg(target_os = "linux")]
fn platform_autostart_path() -> Option<PathBuf> {
    let config_home = env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| BaseDirs::new().map(|dirs| dirs.home_dir().join(".config")))?;
    Some(
        config_home
            .join("autostart")
            .join(format!("{LABEL}.desktop")),
    )
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn platform_autostart_path() -> Option<PathBuf> {
    None
}

pub fn render_launch_agent_plist(exe: &Path, conf_path: &Path) -> String {
    let exe = xml_escape(&exe.to_string_lossy());
    let conf = xml_escape(&conf_path.to_string_lossy());
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n\
<dict>\n\
\t<key>Label</key>\n\
\t<string>{LABEL}</string>\n\
\t<key>AssociatedBundleIdentifiers</key>\n\
\t<array>\n\
\t\t<string>run.navix</string>\n\
\t</array>\n\
\t<key>ProgramArguments</key>\n\
\t<array>\n\
\t\t<string>{exe}</string>\n\
\t\t<string>quick-terminal</string>\n\
\t\t<string>--config</string>\n\
\t\t<string>{conf}</string>\n\
\t</array>\n\
\t<key>RunAtLoad</key>\n\
\t<true/>\n\
\t<key>LimitLoadToSessionType</key>\n\
\t<string>Aqua</string>\n\
</dict>\n\
</plist>\n"
    )
}

pub fn render_desktop_entry(exe: &Path, conf_path: &Path) -> String {
    let exec = quote_desktop_arg(&exe.to_string_lossy());
    let conf = quote_desktop_arg(&conf_path.to_string_lossy());
    format!(
        "[Desktop Entry]\n\
Type=Application\n\
Name=Navix Quick Terminal\n\
Comment=Navix Quick Terminal background helper\n\
Exec={exec} quick-terminal --config {conf}\n\
Terminal=false\n\
NoDisplay=true\n\
X-GNOME-Autostart-enabled=true\n"
    )
}

fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn quote_desktop_arg(input: &str) -> String {
    let escaped = input
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('$', "\\$")
        .replace('`', "\\`");
    format!("\"{escaped}\"")
}

pub fn install_at(path: &Path, exe: &Path, conf_path: &Path) -> io::Result<()> {
    let content = if cfg!(target_os = "macos") {
        render_launch_agent_plist(exe, conf_path)
    } else {
        render_desktop_entry(exe, conf_path)
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp.{}", process::id()));
    fs::write(&tmp, content)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn uninstall_at(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

pub fn install(_paths: &QuickPaths, exe: &Path, conf_path: &Path) -> io::Result<()> {
    let path = autostart_path().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "no autostart directory is available",
        )
    })?;
    install_at(&path, exe, conf_path)?;
    #[cfg(target_os = "macos")]
    activate_launch_agent(&path);
    Ok(())
}

pub fn uninstall() -> io::Result<()> {
    let Some(path) = autostart_path() else {
        return Ok(());
    };
    #[cfg(target_os = "macos")]
    if path.exists() {
        deactivate_launch_agent(&path);
    }
    uninstall_at(&path)
}

/// Returns true when the given autostart entry launches the helper for
/// `conf_path`. Used when a disabled helper starts at login so it only removes
/// an entry that belongs to its own configuration.
pub fn references_config(path: &Path, conf_path: &Path) -> bool {
    let Ok(content) = fs::read_to_string(path) else {
        return false;
    };
    let raw = conf_path.to_string_lossy();
    if content.contains(raw.as_ref()) {
        return true;
    }
    let escaped_xml = xml_escape(&raw);
    escaped_xml != raw && content.contains(&escaped_xml)
}

/// Removes an autostart entry only if it points at `conf_path`. Returns true
/// when an entry was removed.
pub fn uninstall_if_config(conf_path: &Path) -> io::Result<bool> {
    let Some(path) = autostart_path() else {
        return Ok(false);
    };
    uninstall_if_config_at(&path, conf_path)
}

pub(crate) fn uninstall_if_config_at(path: &Path, conf_path: &Path) -> io::Result<bool> {
    if !references_config(path, conf_path) {
        return Ok(false);
    }
    #[cfg(target_os = "macos")]
    deactivate_launch_agent(path);
    uninstall_at(path)?;
    Ok(true)
}

#[cfg(target_os = "macos")]
fn launch_agent_domain() -> String {
    format!("gui/{}", unsafe { libc::getuid() })
}

#[cfg(target_os = "macos")]
fn activate_launch_agent(path: &Path) {
    use std::process::{Command, Stdio};
    let domain = launch_agent_domain();
    let _ = Command::new("launchctl")
        .arg("bootout")
        .arg(&domain)
        .arg(path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = Command::new("launchctl")
        .arg("bootstrap")
        .arg(&domain)
        .arg(path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(target_os = "macos")]
fn deactivate_launch_agent(path: &Path) {
    use std::process::{Command, Stdio};
    let _ = Command::new("launchctl")
        .arg("bootout")
        .arg(launch_agent_domain())
        .arg(path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}
