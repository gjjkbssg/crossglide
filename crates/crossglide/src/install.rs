#[cfg(any(windows, target_os = "macos", test))]
use std::path::Path;
#[cfg(any(windows, target_os = "macos"))]
use std::path::PathBuf;
#[cfg(any(windows, target_os = "macos"))]
use std::process::Command;

#[cfg(any(windows, target_os = "macos"))]
use crate::paths;

#[cfg(windows)]
const TASK_NAME: &str = "crossglide";
#[cfg(any(target_os = "macos", test))]
const LAUNCH_AGENT: &str = "dev.crossglide.host";

#[cfg(any(windows, target_os = "macos"))]
fn output(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("cannot run {program}: {e}"))?;
    if !out.status.success() {
        let detail = String::from_utf8_lossy(&out.stderr);
        return Err(format!("{program} {} failed: {}", args.join(" "), detail.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

#[cfg(any(windows, target_os = "macos"))]
fn replace_file(from: &Path, to: &Path) -> Result<(), String> {
    if from == to {
        return Ok(());
    }
    let staged = to.with_extension("new");
    std::fs::copy(from, &staged).map_err(|e| format!("cannot copy {} to {}: {e}", from.display(), staged.display()))?;
    std::fs::rename(&staged, to).map_err(|e| format!("cannot replace {}: {e}", to.display()))
}

#[cfg(any(windows, target_os = "macos", test))]
fn escape_xml(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(any(windows, test))]
pub fn task_xml(user: &str, command: &Path) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <RestartOnFailure>
      <Interval>PT1M</Interval>
      <Count>5</Count>
    </RestartOnFailure>
    <Enabled>true</Enabled>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{command}</Command>
      <Arguments>agent</Arguments>
    </Exec>
  </Actions>
</Task>
"#,
        user = escape_xml(user),
        command = escape_xml(&command.display().to_string()),
    )
}

#[cfg(any(target_os = "macos", test))]
pub fn launch_agent_plist(program: &Path) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LAUNCH_AGENT}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{program}</string>
    <string>host</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>ProcessType</key>
  <string>Interactive</string>
  <key>LimitLoadToSessionType</key>
  <string>Aqua</string>
</dict>
</plist>
"#,
        program = escape_xml(&program.display().to_string()),
    )
}

#[cfg(any(windows, target_os = "macos"))]
fn installed(name: &str) -> Result<(PathBuf, PathBuf), String> {
    let source = std::env::current_exe().map_err(|e| format!("cannot locate this program: {e}"))?;
    let dir = paths::install_dir()?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    Ok((source.with_file_name(name), dir.join(name)))
}

#[cfg(windows)]
pub fn install() -> Result<(), String> {
    let _ = output("schtasks", &["/End", "/TN", TASK_NAME]);
    std::thread::sleep(std::time::Duration::from_millis(800));
    let mut background = PathBuf::new();
    for name in ["crossglide.exe", "crossglidew.exe"] {
        let (from, to) = installed(name)?;
        replace_file(&from, &to)?;
        background = to;
    }
    let user = output("whoami", &[])?;
    let xml: Vec<u8> = std::iter::once(0xFEFF)
        .chain(task_xml(&user, &background).encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    let definition = background.with_file_name("task.xml");
    std::fs::write(&definition, xml).map_err(|e| format!("cannot write {}: {e}", definition.display()))?;
    output(
        "schtasks",
        &[
            "/Create",
            "/TN",
            TASK_NAME,
            "/XML",
            &definition.display().to_string(),
            "/F",
        ],
    )?;
    output("schtasks", &["/Run", "/TN", TASK_NAME])?;
    println!(
        "installed: {} starts at every logon and is running now",
        background.display()
    );
    Ok(())
}

#[cfg(windows)]
pub fn uninstall() -> Result<(), String> {
    let _ = output("schtasks", &["/End", "/TN", TASK_NAME]);
    output("schtasks", &["/Delete", "/TN", TASK_NAME, "/F"])?;
    println!("removed the {TASK_NAME} logon task");
    Ok(())
}

#[cfg(target_os = "macos")]
fn launch_agent_file() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").ok_or("the HOME environment variable is not set")?;
    Ok(PathBuf::from(home)
        .join("Library/LaunchAgents")
        .join(format!("{LAUNCH_AGENT}.plist")))
}

#[cfg(target_os = "macos")]
pub fn install() -> Result<(), String> {
    let (from, program) = installed("crossglide")?;
    replace_file(&from, &program)?;
    let plist = launch_agent_file()?;
    if let Some(dir) = plist.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    std::fs::write(&plist, launch_agent_plist(&program))
        .map_err(|e| format!("cannot write {}: {e}", plist.display()))?;
    let domain = format!("gui/{}", output("id", &["-u"])?);
    let _ = output("launchctl", &["bootout", &format!("{domain}/{LAUNCH_AGENT}")]);
    output("launchctl", &["bootstrap", &domain, &plist.display().to_string()])?;
    println!(
        "installed: {} starts at every login and is running now",
        program.display()
    );
    println!(
        "macOS will ask once to allow \"crossglide\" under Privacy & Security > Accessibility and Input Monitoring"
    );
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn uninstall() -> Result<(), String> {
    let domain = format!("gui/{}", output("id", &["-u"])?);
    let _ = output("launchctl", &["bootout", &format!("{domain}/{LAUNCH_AGENT}")]);
    let plist = launch_agent_file()?;
    match std::fs::remove_file(&plist) {
        Ok(()) => println!("removed {}", plist.display()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => println!("nothing was installed"),
        Err(e) => return Err(format!("cannot remove {}: {e}", plist.display())),
    }
    Ok(())
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn install() -> Result<(), String> {
    Err("`crossglide install` supports macOS and Windows only".to_owned())
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn uninstall() -> Result<(), String> {
    Err("`crossglide uninstall` supports macOS and Windows only".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_windows_task_runs_interactively_elevated_and_never_times_out() {
        let xml = task_xml(r"LAPTOP\me", Path::new(r"C:\Users\R&D <me>\crossglidew.exe"));
        for needle in [
            "<UserId>LAPTOP\\me</UserId>",
            "<LogonType>InteractiveToken</LogonType>",
            "<RunLevel>HighestAvailable</RunLevel>",
            "<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>",
            "<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>",
            "<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>",
            "<Command>C:\\Users\\R&amp;D &lt;me&gt;\\crossglidew.exe</Command>",
            "<Arguments>agent</Arguments>",
        ] {
            assert!(xml.contains(needle), "task definition lacks {needle}");
        }
    }

    #[test]
    fn the_launch_agent_keeps_the_host_running() {
        let plist = launch_agent_plist(Path::new("/Users/me/Library/Application Support/crossglide/crossglide"));
        for needle in [
            "<string>dev.crossglide.host</string>",
            "<string>/Users/me/Library/Application Support/crossglide/crossglide</string>",
            "<string>host</string>",
            "<key>KeepAlive</key>\n  <true/>",
            "<key>RunAtLoad</key>\n  <true/>",
        ] {
            assert!(plist.contains(needle), "launch agent lacks {needle}");
        }
    }
}
