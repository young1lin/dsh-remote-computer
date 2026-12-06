//! The Hub pin (protocol/page-tunnel-v0.md, "Hub pinning", step 1): the Hub this machine
//! joined, kept beside the device key as `hub-pin.json`, so the gate never connects to another
//! Hub until the user leaves and joins again with a new link. Nothing is verified yet: the Hub
//! has no identity key and its `welcome` is unsigned, so the pin is a remembered choice, not
//! a cryptographic check (step 2 is a change to the protocol when it is built).

//! `join` writes the pin; `start` refuses a Hub other than the pinned one; the two terminal
//! ends of a tunnel (`machine_revoked`, `machine_left`) remove the pin with the device key.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The file name, in the device key directory.
pub const PIN_FILE: &str = "hub-pin.json";

/// What is kept: the Hub's web origin as the join link named it, and its tunnel url.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HubPin {
    /// `https://host:port`, without a path.
    pub origin: String,
    /// `wss://host:port/tunnel` (the gate's own dial, which may differ from the origin when
    /// the gate reaches the Hub on loopback while browsers go through a proxy).
    pub tunnel_url: String,
}

/// Where the pin lives for a device key given as a directory (a drc home) or as a file.
pub fn pin_path(device_key: &Path) -> PathBuf {
    if device_key.is_dir() {
        device_key.join(PIN_FILE)
    } else {
        device_key.parent().unwrap_or(Path::new(".")).join(PIN_FILE)
    }
}

/// The pin, `None` when there is none. A pin that cannot be parsed is an error: a user who
/// edited it by hand should hear about it rather than silently join another Hub.
pub fn read(path: &Path) -> Result<Option<HubPin>, String> {
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read the Hub pin {}: {e}", path.display())),
        Ok(text) => serde_json::from_str::<HubPin>(&text).map(Some).map_err(|e| format!("the Hub pin {} is not a pin: {e}", path.display())),
    }
}

/// Write the pin (replacing an older one only through a join, which is the caller's business).
pub fn write(path: &Path, pin: &HubPin) -> Result<(), String> {
    let text = serde_json::to_string_pretty(pin).map_err(|e| e.to_string())?;
    std::fs::write(path, text + "\n").map_err(|e| format!("cannot write the Hub pin {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// Remove the pin; `false` when there was none.
pub fn remove(path: &Path) -> Result<bool, String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("cannot remove the Hub pin {}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pin_round_trips_beside_the_key_and_is_removed_cleanly() {
        let dir = tempfile::tempdir().expect("a temp home");
        let path = pin_path(dir.path());
        assert_eq!(path, dir.path().join(PIN_FILE));
        assert_eq!(pin_path(&dir.path().join("identity.json")), path, "a key file: the pin sits beside it");
        assert_eq!(read(&path).unwrap(), None);
        let pin = HubPin { origin: "https://localhost:8443".to_owned(), tunnel_url: "ws://127.0.0.1:50597/tunnel".to_owned() };
        write(&path, &pin).unwrap();
        assert_eq!(read(&path).unwrap(), Some(pin));
        assert!(remove(&path).unwrap());
        assert!(!remove(&path).unwrap());
        std::fs::write(&path, "{ not json").unwrap();
        assert!(read(&path).unwrap_err().contains("not a pin"));
    }
}
