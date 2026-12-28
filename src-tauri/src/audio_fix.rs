//! Automatic Linux ALSA/PipeWire output-only profile recovery.
//!
//! When PipeWire/WirePlumber switches an analog audio card to an output-only
//! profile (for example `output:analog-stereo`), no non-monitor input source
//! exists and `handy-recorder` sees no microphone. Before starting a recording,
//! this module checks `pactl` and switches an eligible card back to a duplex
//! (`output:*+input:*`) profile when needed.

#[cfg(target_os = "linux")]
use log::{debug, info, warn};
#[cfg(target_os = "linux")]
use serde_json::Value;
#[cfg(target_os = "linux")]
use std::process::Command;
#[cfg(target_os = "linux")]
use std::thread;
#[cfg(target_os = "linux")]
use std::time::Duration;

#[cfg(target_os = "linux")]
const NO_MICROPHONE_USER_MSG: &str =
    "Nenhum microfone encontrado. Verifique se ele está conectado.";

/// Parses `pactl -f json list sources` output and returns `true` if at least
/// one non-monitor audio source is present.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn tem_microfone_em_json(json: &str) -> Result<bool, String> {
    let parsed: Value =
        serde_json::from_str(json).map_err(|e| format!("Invalid pactl sources JSON: {e}"))?;
    let sources = parsed
        .as_array()
        .ok_or_else(|| "Expected JSON array from pactl list sources".to_string())?;

    for source in sources {
        if let Some(name) = source.get("name").and_then(Value::as_str) {
            if !name.is_empty() && !name.ends_with(".monitor") {
                return Ok(true);
            }
        }
    }

    Ok(false)
}

/// Parses `pactl -f json list cards` output and returns `(card_name, profile_name)`
/// for the first card whose active profile has no `input:` and that offers a
/// duplex profile (`output:analog-stereo` + `input:analog-stereo`, or fallback
/// any `output:` + `input:`).
#[cfg(any(target_os = "linux", test))]
pub(crate) fn encontrar_perfil_duplex_em_json(
    json: &str,
) -> Result<Option<(String, String)>, String> {
    let parsed: Value =
        serde_json::from_str(json).map_err(|e| format!("Invalid pactl cards JSON: {e}"))?;
    let cards = parsed
        .as_array()
        .ok_or_else(|| "Expected JSON array from pactl list cards".to_string())?;

    for card in cards {
        let Some(card_name) = card.get("name").and_then(Value::as_str) else {
            continue;
        };
        if card_name.is_empty() {
            continue;
        }

        let active_profile = card
            .get("active_profile")
            .and_then(Value::as_str)
            .unwrap_or("");
        if active_profile.contains("input:") {
            continue;
        }

        let Some(profiles) = card.get("profiles").and_then(Value::as_object) else {
            continue;
        };

        let is_profile_available = |meta: &Value| -> bool {
            meta.get("available").and_then(Value::as_bool) != Some(false)
        };

        if let Some((profile_name, _)) = profiles.iter().find(|(name, meta)| {
            is_profile_available(meta)
                && name.contains("output:analog-stereo")
                && name.contains("input:analog-stereo")
        }) {
            return Ok(Some((card_name.to_string(), profile_name.clone())));
        }

        if let Some((profile_name, _)) = profiles.iter().find(|(name, meta)| {
            is_profile_available(meta) && name.contains("output:") && name.contains("input:")
        }) {
            return Ok(Some((card_name.to_string(), profile_name.clone())));
        }
    }

    Ok(None)
}

#[cfg(target_os = "linux")]
fn run_pactl_json(args: &[&str]) -> Result<String, String> {
    let output = Command::new("pactl")
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .map_err(|e| format!("Failed to execute pactl {:?}: {e}", args))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "pactl {:?} exited with {}: {}",
            args,
            output.status,
            stderr.trim()
        ));
    }

    String::from_utf8(output.stdout)
        .map_err(|e| format!("Non-UTF-8 output from pactl {:?}: {e}", args))
}

#[cfg(target_os = "linux")]
fn tem_microfone() -> Result<bool, String> {
    let stdout = run_pactl_json(&["-f", "json", "list", "sources"])?;
    tem_microfone_em_json(&stdout)
}

/// Checks if a non-monitor microphone source is available on Linux. If not,
/// attempts to switch an output-only ALSA/PipeWire card to a duplex profile.
///
/// Returns `Ok(true)` if a card profile was switched and a microphone appeared,
/// `Ok(false)` if a microphone was already present (or on non-Linux), and
/// `Err(user_message)` if no microphone could be found or recovered.
#[cfg(target_os = "linux")]
pub fn corrigir_microfone_se_precisar() -> Result<bool, String> {
    match tem_microfone() {
        Ok(true) => return Ok(false),
        Ok(false) => {
            debug!("No non-monitor audio source found; checking cards for duplex profile");
        }
        Err(err) => {
            warn!("Failed to query audio sources via pactl: {err}");
            return Err(NO_MICROPHONE_USER_MSG.to_string());
        }
    }

    let cards_json = match run_pactl_json(&["-f", "json", "list", "cards"]) {
        Ok(json) => json,
        Err(err) => {
            warn!("Failed to query audio cards via pactl: {err}");
            return Err(NO_MICROPHONE_USER_MSG.to_string());
        }
    };

    let candidate = match encontrar_perfil_duplex_em_json(&cards_json) {
        Ok(Some(pair)) => pair,
        Ok(None) => {
            warn!("No eligible output-only card with a duplex profile found");
            return Err(NO_MICROPHONE_USER_MSG.to_string());
        }
        Err(err) => {
            warn!("Failed to parse pactl cards JSON: {err}");
            return Err(NO_MICROPHONE_USER_MSG.to_string());
        }
    };

    let (card_name, profile_name) = candidate;
    let output = match Command::new("pactl")
        .args(["set-card-profile", &card_name, &profile_name])
        .env("LC_ALL", "C")
        .output()
    {
        Ok(out) => out,
        Err(err) => {
            warn!("Failed to run pactl set-card-profile: {err}");
            return Err(NO_MICROPHONE_USER_MSG.to_string());
        }
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        warn!(
            "pactl set-card-profile failed for card '{card_name}' profile '{profile_name}': {}",
            stderr.trim()
        );
        return Err(NO_MICROPHONE_USER_MSG.to_string());
    }

    for attempt in 0..5 {
        thread::sleep(Duration::from_millis(200));
        match tem_microfone() {
            Ok(true) => {
                info!(
                    "Microphone reactivated on card '{card_name}' with profile '{profile_name}' (attempt {})",
                    attempt + 1
                );
                return Ok(true);
            }
            Ok(false) => continue,
            Err(err) => {
                warn!("pactl list sources check failed after profile switch: {err}");
            }
        }
    }

    warn!(
        "Switched card '{card_name}' to '{profile_name}', but no microphone source appeared after retries"
    );
    Err(NO_MICROPHONE_USER_MSG.to_string())
}

#[cfg(not(target_os = "linux"))]
pub fn corrigir_microfone_se_precisar() -> Result<bool, String> {
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::{encontrar_perfil_duplex_em_json, tem_microfone_em_json};

    #[test]
    fn sources_only_monitor_returns_false() {
        let json = r#"[
            {"name": "alsa_output.pci-0000_00_1f.3.analog-stereo.monitor"},
            {"name": "alsa_output.pci-0000_01_00.1.hdmi-stereo.monitor"}
        ]"#;
        assert_eq!(tem_microfone_em_json(json), Ok(false));
    }

    #[test]
    fn sources_with_analog_mic_returns_true() {
        let json = r#"[
            {"name": "alsa_output.pci-0000_00_1f.3.analog-stereo.monitor"},
            {"name": "alsa_input.pci-0000_00_1f.3.analog-stereo"}
        ]"#;
        assert_eq!(tem_microfone_em_json(json), Ok(true));
    }

    #[test]
    fn card_with_output_only_active_profile_selects_duplex_profile() {
        let json = r#"[
            {
                "name": "alsa_card.pci-0000_00_1f.3",
                "active_profile": "output:analog-stereo",
                "profiles": {
                    "output:analog-stereo": {"available": true},
                    "output:analog-stereo+input:analog-stereo": {"available": true}
                }
            }
        ]"#;
        assert_eq!(
            encontrar_perfil_duplex_em_json(json),
            Ok(Some((
                "alsa_card.pci-0000_00_1f.3".to_string(),
                "output:analog-stereo+input:analog-stereo".to_string()
            )))
        );
    }

    #[test]
    fn hdmi_card_without_input_profile_is_ignored() {
        let json = r#"[
            {
                "name": "alsa_card.pci-0000_01_00.1",
                "active_profile": "output:hdmi-stereo",
                "profiles": {
                    "output:hdmi-stereo": {"available": true},
                    "output:hdmi-surround": {"available": true}
                }
            }
        ]"#;
        assert_eq!(encontrar_perfil_duplex_em_json(json), Ok(None));
    }

    #[test]
    fn card_already_using_input_profile_is_ignored() {
        let json = r#"[
            {
                "name": "alsa_card.pci-0000_00_1f.3",
                "active_profile": "output:analog-stereo+input:analog-stereo",
                "profiles": {
                    "output:analog-stereo": {"available": true},
                    "output:analog-stereo+input:analog-stereo": {"available": true}
                }
            }
        ]"#;
        assert_eq!(encontrar_perfil_duplex_em_json(json), Ok(None));
    }
}
