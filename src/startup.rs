//! Per-user Windows startup registration. Uses a stable HKCU Run value, never machine-wide.
use anyhow::{anyhow, Context, Result};
use std::process::Command;

/// Register or remove ClipVault from the current user's Windows logon startup.
/// This does not require elevation and is idempotent (one stable value name).
pub fn apply(enabled: bool) -> Result<()> {
    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE: &str = "ClipVault";
    if enabled {
        let exe = std::env::current_exe().context("locate ClipVault executable for startup")?;
        let quoted = format!("\"{}\"", exe.display());
        let status = Command::new("reg.exe")
            .args(["add", KEY, "/v", VALUE, "/t", "REG_SZ", "/d", &quoted, "/f"])
            .status()
            .context("run reg.exe to enable startup")?;
        if !status.success() {
            return Err(anyhow!(
                "Windows refused to register ClipVault in the current user's startup"
            ));
        }
    } else {
        // Query first so an absent value is a successful no-op on every Windows locale.
        let query = Command::new("reg.exe")
            .args(["query", KEY, "/v", VALUE])
            .output()
            .context("query ClipVault startup registration")?;
        if query.status.success() {
            let status = Command::new("reg.exe")
                .args(["delete", KEY, "/v", VALUE, "/f"])
                .status()
                .context("run reg.exe to disable startup")?;
            if !status.success() {
                return Err(anyhow!("Windows could not remove ClipVault from startup"));
            }
        }
    }
    Ok(())
}
