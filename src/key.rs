//! The per-installation IPC key that authenticates the client and the daemon
//! to each other.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

/// Length of the key in bytes.
pub const KEY_LEN: usize = 32;

/// The shared secret stored in `<OXMGR_HOME>/daemon.key`.
///
/// Its `Debug` output is redacted and its memory is overwritten on drop.
#[derive(Clone)]
pub struct IpcKey([u8; KEY_LEN]);

impl IpcKey {
    /// Builds a key from raw bytes.
    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self(bytes)
    }

    /// Parses the 64-character hexadecimal form used in the key file.
    pub fn from_hex(text: &str) -> Result<Self> {
        parse_hex(text.trim(), "<inline>")
    }

    /// Reads and validates a key file.
    ///
    /// On Unix the file must be owned by the current user and must not be
    /// accessible to group or others (mode `0600` or stricter), the same rule
    /// the daemon and CLI enforce: whoever can read the key controls the daemon,
    /// and whoever can write it can impersonate the daemon.
    pub async fn load(path: &Path) -> Result<Self> {
        let path = path.to_path_buf();
        let metadata = match tokio::fs::metadata(&path).await {
            Ok(metadata) => metadata,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(Error::KeyNotFound { path });
            }
            Err(err) => return Err(Error::Io(err)),
        };
        check_private(&path, &metadata)?;
        let contents = tokio::fs::read_to_string(&path).await?;
        parse_hex(contents.trim(), &path.display().to_string())
    }

    pub(crate) fn bytes(&self) -> &[u8; KEY_LEN] {
        &self.0
    }
}

impl fmt::Debug for IpcKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("IpcKey(<redacted>)")
    }
}

impl Drop for IpcKey {
    fn drop(&mut self) {
        // Best effort: volatile-free zeroing is fine for a defence-in-depth measure.
        self.0.iter_mut().for_each(|byte| *byte = 0);
        std::hint::black_box(&self.0);
    }
}

fn parse_hex(text: &str, source_name: &str) -> Result<IpcKey> {
    if text.len() != KEY_LEN * 2 {
        return Err(Error::KeyInvalid {
            source_name: source_name.to_string(),
            reason: format!(
                "expected {} hexadecimal characters, found {}",
                KEY_LEN * 2,
                text.len()
            ),
        });
    }
    let mut bytes = [0_u8; KEY_LEN];
    hex::decode_to_slice(text, &mut bytes).map_err(|err| Error::KeyInvalid {
        source_name: source_name.to_string(),
        reason: err.to_string(),
    })?;
    Ok(IpcKey(bytes))
}

#[cfg(unix)]
fn check_private(path: &Path, metadata: &std::fs::Metadata) -> Result<()> {
    use std::os::unix::fs::MetadataExt;

    let uid = nix::unistd::Uid::effective().as_raw();
    if metadata.uid() != uid {
        return Err(Error::KeyInsecure {
            path: PathBuf::from(path),
            reason: format!(
                "it is owned by uid {}, not by the current user (uid {uid})",
                metadata.uid()
            ),
        });
    }
    let mode = metadata.mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(Error::KeyInsecure {
            path: PathBuf::from(path),
            reason: format!("other users can access it (mode {mode:o}); run `chmod 600` on it"),
        });
    }
    Ok(())
}

#[cfg(not(unix))]
fn check_private(_: &Path, _: &std::fs::Metadata) -> Result<()> {
    // The key lives in the user's profile directory, whose ACL is private.
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;

    const HEX: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    #[test]
    fn parses_hex_and_redacts_debug() {
        let key = IpcKey::from_hex(HEX).expect("valid key");
        assert_eq!(key.bytes()[31], 0x1f);
        assert_eq!(format!("{key:?}"), "IpcKey(<redacted>)");
    }

    #[test]
    fn rejects_wrong_length_and_bad_digits() {
        assert_eq!(
            IpcKey::from_hex("abcd").expect_err("short").code(),
            ErrorCode::KeyInvalid
        );
        let bad = "zz".repeat(32);
        assert_eq!(
            IpcKey::from_hex(&bad).expect_err("bad").code(),
            ErrorCode::KeyInvalid
        );
    }

    #[tokio::test]
    async fn missing_file_is_key_not_found() {
        let dir = tempfile::tempdir().expect("tempdir");
        let err = IpcKey::load(&dir.path().join("daemon.key"))
            .await
            .expect_err("missing");
        assert_eq!(err.code(), ErrorCode::KeyNotFound);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn world_readable_key_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("daemon.key");
        std::fs::write(&path, HEX).expect("write");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        let err = IpcKey::load(&path).await.expect_err("insecure");
        assert_eq!(err.code(), ErrorCode::KeyInsecure);

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        IpcKey::load(&path).await.expect("private key loads");
    }
}
