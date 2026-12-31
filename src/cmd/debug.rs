#[cfg(target_os = "linux")]
use std::fs;
use std::{env, ffi::CStr};

use anyhow::Result;
use wgpu::{
    BackendOptions, Backends, DeviceType, Instance, InstanceDescriptor, InstanceFlags,
    MemoryBudgetThresholds, wgt::AdapterInfo,
};

use crate::log::Log;

/// Prints concise diagnostic information for issue reports.
pub fn run(config_path: &str, paths: bool) -> Result<()> {
    print!("{}", render(config_path, paths));
    Ok(())
}

/// Builds the diagnostic report, one `key: value` line per item.
pub fn render(config_path: &str, paths: bool) -> String {
    let mut lines = vec![
        format!("navix: {}", env!("CARGO_PKG_VERSION")),
        format!(
            "build: {}",
            if cfg!(debug_assertions) {
                "debug"
            } else {
                "release"
            }
        ),
        format!("os: {}", os_name()),
        format!("kernel: {}", kernel_name()),
        format!("arch: {}", env::consts::ARCH),
        format!(
            "cpu: {}",
            std::thread::available_parallelism()
                .map(usize::from)
                .unwrap_or(0)
        ),
        format!("session: {}", session_kind()),
        format!("terminal: {}", terminal_name()),
        format!(
            "shell: {}",
            env::var("SHELL").unwrap_or_else(|_| "unknown".to_owned())
        ),
        format!(
            "locale: {}",
            env::var("LC_ALL")
                .or_else(|_| env::var("LANG"))
                .unwrap_or_else(|_| "unknown".to_owned())
        ),
    ];
    if paths {
        lines.push(format!("config: {config_path}"));
        lines.push(format!("log: {}", Log::path()));
    }
    lines.extend(gpu_lines());
    lines.join("\n") + "\n"
}

fn gpu_lines() -> Vec<String> {
    let backends = if cfg!(target_os = "macos") {
        Backends::METAL
    } else {
        Backends::VULKAN | Backends::GL
    };
    let instance = Instance::new(InstanceDescriptor {
        backends,
        flags: InstanceFlags::default(),
        backend_options: BackendOptions::default(),
        memory_budget_thresholds: MemoryBudgetThresholds::default(),
        display: None,
    });
    let adapters = pollster::block_on(instance.enumerate_adapters(backends));
    if adapters.is_empty() {
        return vec!["gpu: unavailable".to_owned()];
    }
    adapters
        .into_iter()
        .map(|adapter| format_gpu(&adapter.get_info()))
        .collect()
}

fn format_gpu(info: &AdapterInfo) -> String {
    let kind = match info.device_type {
        DeviceType::IntegratedGpu => "integrated",
        DeviceType::DiscreteGpu => "discrete",
        DeviceType::VirtualGpu => "virtual",
        DeviceType::Cpu => "software",
        DeviceType::Other => "other",
    };
    let backend = format!("{:?}", info.backend).to_lowercase();
    let mut details = vec![kind.to_owned(), backend];
    if !info.driver.is_empty() {
        details.push(format!("driver={}", info.driver));
    }
    if !info.driver_info.is_empty() {
        details.push(format!("driver_info={}", info.driver_info));
    }
    format!("gpu: {} ({})", info.name, details.join(", "))
}

fn os_name() -> String {
    #[cfg(target_os = "macos")]
    {
        let version = std::process::Command::new("sw_vers")
            .arg("-productVersion")
            .output()
            .ok()
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
            .filter(|v| !v.is_empty());
        match version {
            Some(version) => format!("macOS {version}"),
            None => "macOS".to_owned(),
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(contents) = fs::read_to_string("/etc/os-release")
            && let Some(name) = parse_os_release_pretty_name(&contents)
        {
            return name;
        }
        let (sysname, _, _) = uname();
        if sysname.is_empty() {
            "Linux".to_owned()
        } else {
            sysname
        }
    }
}

#[cfg(target_os = "linux")]
fn parse_os_release_pretty_name(contents: &str) -> Option<String> {
    for line in contents.lines() {
        let Some(value) = line.strip_prefix("PRETTY_NAME=") else {
            continue;
        };
        let value = value.trim().trim_matches('"').trim_matches('\'');
        if !value.is_empty() {
            return Some(value.to_owned());
        }
    }
    None
}

fn kernel_name() -> String {
    let (sysname, release, machine) = uname();
    if sysname.is_empty() {
        "unknown".to_owned()
    } else if release.is_empty() {
        format!("{sysname} ({machine})")
    } else {
        format!("{sysname} {release}")
    }
}

fn uname() -> (String, String, String) {
    let mut uts = std::mem::MaybeUninit::<libc::utsname>::uninit();
    if unsafe { libc::uname(uts.as_mut_ptr()) } != 0 {
        return (String::new(), String::new(), String::new());
    }
    let uts = unsafe { uts.assume_init() };
    (
        c_array_string(&uts.sysname),
        c_array_string(&uts.release),
        c_array_string(&uts.machine),
    )
}

fn c_array_string(buf: &[libc::c_char]) -> String {
    unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

fn session_kind() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "macos"
    }
    #[cfg(target_os = "linux")]
    {
        if env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()) {
            "wayland"
        } else if env::var_os("DISPLAY").is_some_and(|v| !v.is_empty()) {
            "x11"
        } else {
            "tty"
        }
    }
}

fn terminal_name() -> String {
    let program = env::var("TERM_PROGRAM").ok().filter(|v| !v.is_empty());
    let version = env::var("TERM_PROGRAM_VERSION")
        .ok()
        .filter(|v| !v.is_empty());
    let term = env::var("TERM").ok().filter(|v| !v.is_empty());
    match (program, version, term) {
        (Some(program), Some(version), Some(term)) => {
            format!("{program} {version} (TERM={term})")
        },
        (Some(program), Some(version), None) => format!("{program} {version}"),
        (Some(program), None, Some(term)) => format!("{program} (TERM={term})"),
        (Some(program), None, None) => program,
        (None, _, Some(term)) => term,
        _ => "unknown".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_report_is_one_line_per_item() {
        let report = render("/tmp/navix.yaml", false);
        assert!(report.ends_with('\n'));
        for line in report.lines() {
            assert!(line.contains(": "), "line must be key: value: {line}");
        }
        assert!(report.starts_with("navix: "));
        assert!(report.contains("\nos: "));
        assert!(report.contains("\ngpu: "));
        assert!(!report.contains("\nconfig: "));
        assert!(!report.contains("\nlog: "));

        let with_paths = render("/tmp/navix.yaml", true);
        assert!(with_paths.contains("\nconfig: /tmp/navix.yaml\n"));
        assert!(with_paths.contains("\nlog: "));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn parses_linux_pretty_name() {
        assert_eq!(
            parse_os_release_pretty_name("NAME=Arch\nPRETTY_NAME=\"Arch Linux\"\n"),
            Some("Arch Linux".to_owned())
        );
        assert_eq!(parse_os_release_pretty_name("NAME=Arch\n"), None);
    }
}
