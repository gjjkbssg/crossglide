mod agent;
mod clipboard;
mod install;
mod logger;
mod net;
mod paths;

#[cfg(target_os = "macos")]
mod host;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

use std::net::{Ipv4Addr, UdpSocket};
use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

use crossglide_core::agent::Injector;
use crossglide_core::clipboard::Clipboard;
use crossglide_core::config::Config;
use crossglide_core::crypto::Psk;

const USAGE: &str = "\
crossglide - one keyboard and mouse for a Mac and a Windows PC

  crossglide pair      (Mac) create the shared key and show the command to run on Windows
  crossglide host      (Mac) share this Mac's keyboard and mouse
  crossglide agent     (Windows) accept the Mac's keyboard and mouse
                   --key HEX     shared key from `crossglide pair` (saved on first use)
                   --host ADDR   the Mac's address; found automatically when omitted
                   --dry-run     print input instead of injecting it
  crossglide doctor    check configuration, permissions and network
  crossglide install   start automatically at login (Mac: host, Windows: agent, no window)
  crossglide uninstall stop starting automatically

Push the cursor through the screen edge to cross over (host.side in the config,
default right). Ctrl+Cmd+Esc brings the cursor back to the Mac.";

fn load_config() -> Result<(Config, String, std::path::PathBuf), String> {
    let path = paths::config_file()?;
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    let config = Config::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((config, text, path))
}

fn save_config(path: &Path, text: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    std::fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn pair() -> Result<(), String> {
    let (config, text, path) = load_config()?;
    let key = match config.key {
        Some(key) => key,
        None => {
            let key = Psk::generate().map_err(|e| e.to_string())?;
            save_config(&path, &format!("key = \"{}\"\n{text}", key.to_hex()))?;
            key
        }
    };
    println!("Key stored in {}", path.display());
    println!(
        "\nOn the Windows PC run:\n\n  crossglide.exe agent --key {}\n",
        key.to_hex()
    );
    let addresses: Vec<String> = net::local_ipv4().iter().map(|(ip, _)| ip.to_string()).collect();
    println!(
        "If Windows cannot find this Mac by itself, add: --host <one of: {}>",
        addresses.join(", ")
    );
    println!("Then start sharing on this Mac with: crossglide host");
    Ok(())
}

#[cfg(target_os = "macos")]
fn host() -> Result<(), String> {
    let (config, _, _) = load_config()?;
    host::run(config, system_clipboard)
}

#[cfg(not(target_os = "macos"))]
fn host() -> Result<(), String> {
    Err("`crossglide host` captures the keyboard and mouse and currently runs on macOS only".to_owned())
}

#[cfg(target_os = "macos")]
fn system_clipboard() -> Option<Box<dyn Clipboard>> {
    Some(Box::new(macos::Pasteboard::general()))
}

#[cfg(windows)]
fn system_clipboard() -> Option<Box<dyn Clipboard>> {
    Some(Box::new(windows::SystemClipboard::new()))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn system_clipboard() -> Option<Box<dyn Clipboard>> {
    None
}

#[cfg(windows)]
fn real_injector() -> Result<Box<dyn Injector>, String> {
    Ok(Box::new(windows::SendInputInjector::new()))
}

#[cfg(not(windows))]
fn real_injector() -> Result<Box<dyn Injector>, String> {
    Err("`crossglide agent` injects input on Windows only; pass --dry-run to print the input on this system".to_owned())
}

#[cfg(windows)]
fn stop_flag() -> &'static AtomicBool {
    windows::stop_on_console_close()
}

#[cfg(not(windows))]
fn stop_flag() -> &'static AtomicBool {
    static NEVER: AtomicBool = AtomicBool::new(false);
    &NEVER
}

fn agent(args: &[String]) -> Result<(), String> {
    let (config, text, path) = load_config()?;
    let mut key = config.key;
    let mut host = config.agent_host;
    let mut dry_run = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dry-run" => dry_run = true,
            "--key" => {
                let hex = args.next().ok_or("--key needs a value")?;
                let given = Psk::from_hex(hex)
                    .ok_or("--key must be the 64 hexadecimal characters printed by `crossglide pair`")?;
                if key.is_none() {
                    save_config(&path, &format!("key = \"{}\"\n{text}", given.to_hex()))?;
                    println!("Key saved to {}", path.display());
                }
                key = Some(given);
            }
            "--host" => host = Some(args.next().ok_or("--host needs a value")?.clone()),
            other => return Err(format!("unknown option `{other}`\n\n{USAGE}")),
        }
    }
    let psk = key.ok_or("no key is configured; run `crossglide pair` on the Mac and pass its --key here")?;
    let mut injector: Box<dyn Injector> = if dry_run {
        Box::new(agent::LogInjector)
    } else {
        real_injector()?
    };
    let clipboard: Option<clipboard::Factory> = (config.clipboard && !dry_run).then_some(system_clipboard);
    agent::run(
        agent::Options {
            psk,
            port: config.port,
            host,
            clipboard,
        },
        injector.as_mut(),
        stop_flag(),
    )
}

fn doctor() -> Result<(), String> {
    let (config, _, path) = load_config()?;
    let mut problems = 0;
    let mut check = |ok: bool, label: &str, fix: &str| {
        println!("[{}] {label}", if ok { " ok " } else { "FAIL" });
        if !ok {
            println!("       {fix}");
            problems += 1;
        }
    };
    println!("config: {}", path.display());
    check(
        config.key.is_some(),
        "shared key configured",
        "run `crossglide pair` on the Mac",
    );
    let addresses: Vec<String> = net::local_ipv4().iter().map(|(ip, _)| ip.to_string()).collect();
    check(
        !addresses.is_empty(),
        &format!("network addresses: {}", addresses.join(", ")),
        "connect to a network",
    );
    #[cfg(target_os = "macos")]
    {
        check(
            UdpSocket::bind((Ipv4Addr::UNSPECIFIED, config.port)).is_ok(),
            &format!("UDP port {} is free", config.port),
            "another program (or a running `crossglide host`) is using the port",
        );
        check(
            macos::accessibility_granted(false),
            "Accessibility permission",
            "System Settings > Privacy & Security > Accessibility: enable the app that runs crossglide",
        );
        check(
            macos::input_monitoring_granted(false),
            "Input Monitoring permission",
            "System Settings > Privacy & Security > Input Monitoring: enable the app that runs crossglide",
        );
        let displays = macos::displays();
        check(
            !displays.is_empty(),
            &format!("displays: {displays:?}"),
            "no active display found",
        );
    }
    #[cfg(not(target_os = "macos"))]
    check(
        UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).is_ok(),
        "UDP sockets available",
        "the system refused to open a UDP socket",
    );
    if problems == 0 {
        Ok(())
    } else {
        Err(format!("{problems} problem(s) found"))
    }
}

pub fn run() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    logger::init(paths::log_file().ok().as_deref());
    let result = match args.first().map(String::as_str) {
        Some("pair") => pair(),
        Some("host") => host(),
        Some("agent") => agent(args.get(1..).unwrap_or_default()),
        Some("doctor") => doctor(),
        Some("install") => install::install(),
        Some("uninstall") => install::uninstall(),
        Some("help" | "--help" | "-h") | None => {
            println!("{USAGE}");
            Ok(())
        }
        Some(other) => Err(format!("unknown command `{other}`\n\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            logger::write("error: ", format_args!("{e}"));
            ExitCode::FAILURE
        }
    }
}
