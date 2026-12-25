// Hide the console window on Windows release builds, unless started from a terminal
// for a command-line job (see attach_console).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// Arguments that mean "act as the command-line program": anything other than the
/// ones the desktop app itself reads.
fn wants_cli() -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--headless" {
            return true;
        }
        if a == "--config" {
            i += 2;
            continue;
        }
        if a.starts_with("--config=") || a == "--fake-audio" || a == "--hidden" {
            i += 1;
            continue;
        }
        return true; // a subcommand such as devices, or --help / --version
    }
    false
}

/// On Linux, without a display there is no window or tray to show.
fn no_display() -> bool {
    cfg!(target_os = "linux")
        && std::env::var_os("DISPLAY").is_none_or(|v| v.is_empty())
        && std::env::var_os("WAYLAND_DISPLAY").is_none_or(|v| v.is_empty())
}

/// Windows: a GUI program has no console. When it is run from a terminal for a
/// command-line job, attach to that terminal so its output is seen.
#[cfg(windows)]
fn attach_console() {
    use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn main() {
    let cli = wants_cli();
    let nodisp = no_display();
    if cli || nodisp {
        #[cfg(windows)]
        attach_console();
        if nodisp && !cli {
            eprintln!("No display found; running headless. Open the address below in a browser.");
        }
        if let Err(e) = vivavox::run_cli() {
            eprintln!("error: {e:#}");
            std::process::exit(1);
        }
        return;
    }
    vivavox_app_lib::run()
}
