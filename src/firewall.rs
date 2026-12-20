use crate::models::GameEntry;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
use winreg::RegKey;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const FW_RULES_SUBKEY: &str =
    r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules";

fn safe_rule_id(id: &str) -> String {
    id.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect()
}

pub fn rule_prefix_for_game(game_id: &str) -> String {
    format!("GameHub_Block_{}", safe_rule_id(game_id))
}

/// Returns all executable paths belonging to a game (launcher + sibling watch process if any).
pub fn target_exes_for_game(game: &GameEntry) -> Vec<String> {
    let mut paths = Vec::new();
    if !game.exe_path.trim().is_empty() {
        paths.push(game.exe_path.clone());
    }
    if let Some(watch) = &game.watch_process_name {
        let sib = Path::new(&game.working_dir).join(watch);
        let sib_str = sib.to_string_lossy().to_string();
        if sib.is_file() && !paths.iter().any(|p| p.eq_ignore_ascii_case(&sib_str)) {
            paths.push(sib_str);
        }
    }
    paths
}

/// Checks (read-only, no admin prompt) whether Windows Firewall currently has an active
/// outbound block rule created by Game Hub for the given game ID.
pub fn is_internet_blocked(game_id: &str) -> bool {
    let prefix = format!("Name={}_", rule_prefix_for_game(game_id));
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let Ok(key) = hklm.open_subkey_with_flags(FW_RULES_SUBKEY, KEY_READ) else {
        return false;
    };
    let lower_prefix = prefix.to_lowercase();
    for name in key.enum_values().flatten().map(|(n, _)| n) {
        if let Ok(s) = key.get_value::<String, _>(&name) {
            let ls = s.to_lowercase();
            if ls.contains(&lower_prefix)
                && ls.contains("action=block")
                && ls.contains("active=true")
                && ls.contains("dir=out")
            {
                return true;
            }
        }
    }
    false
}

/// Blocks or unblocks inbound + outbound internet access for a game via standard
/// Windows Defender Firewall rules (`netsh advfirewall firewall`).
/// Requests standard Windows UAC elevation via `ShellExecute` (`-Verb RunAs`).
pub fn set_internet_blocked(game: &GameEntry, block: bool) -> Result<String, String> {
    let exes = target_exes_for_game(game);
    if exes.is_empty() {
        return Err("No executable path configured for this game.".into());
    }

    let prefix = rule_prefix_for_game(&game.id);
    let mut commands: Vec<String> = Vec::new();

    // Always delete any previous rules for this game first to prevent duplicates
    for (idx, _exe) in exes.iter().enumerate() {
        let name_out = format!("{prefix}_Out_{idx}");
        let name_in = format!("{prefix}_In_{idx}");
        commands.push(format!(
            "netsh advfirewall firewall delete rule name=\"{name_out}\" >nul 2>&1"
        ));
        commands.push(format!(
            "netsh advfirewall firewall delete rule name=\"{name_in}\" >nul 2>&1"
        ));
    }

    if block {
        for (idx, exe) in exes.iter().enumerate() {
            let escaped = exe.replace('"', "");
            let name_out = format!("{prefix}_Out_{idx}");
            let name_in = format!("{prefix}_In_{idx}");
            commands.push(format!(
                "netsh advfirewall firewall add rule name=\"{name_out}\" dir=out action=block program=\"{escaped}\" enable=yes profile=any"
            ));
            commands.push(format!(
                "netsh advfirewall firewall add rule name=\"{name_in}\" dir=in action=block program=\"{escaped}\" enable=yes profile=any"
            ));
        }
    }

    let cmd_body = commands.join(" & ");
    let escaped_body = cmd_body.replace('\'', "''");
    let ps_script = format!(
        "try {{ $p = Start-Process -FilePath 'cmd.exe' -ArgumentList '/c {escaped_body}' -Verb RunAs -WindowStyle Hidden -Wait -PassThru; exit $p.ExitCode }} catch {{ exit 1223 }}"
    );

    let output = Command::new("powershell")
        .args(["-NoProfile", "-Command", &ps_script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Failed invoking Windows Firewall prompt: {e}"))?;

    match output.status.code() {
        Some(0) => {
            if block {
                Ok(format!("Blocked internet access for {}", game.name))
            } else {
                Ok(format!("Allowed internet access for {}", game.name))
            }
        }
        Some(1223) => Err("Firewall change cancelled (UAC prompt declined).".into()),
        other => Err(format!(
            "Firewall update failed (exit code {:?}).",
            other
        )),
    }
}
