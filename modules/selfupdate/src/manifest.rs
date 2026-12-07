//! Release manifest (`AppHub.manifest.json`) and its Ed25519 signature (`AppHub.manifest.sig`, 128 hex characters).
//! Checks, in order: signature over the exact manifest bytes, manifest fields, the exe's size and SHA-256, the tag.
//! Nothing is trusted before the signature passes.

use crate::version::Version;
use apphub_core::json::{self, Json};
use ed25519_compact::{PublicKey, Signature};

pub const MAX_MANIFEST: usize = 4 * 1024;
pub const MAX_SIG: usize = 1024;
pub const MAX_EXE: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub version: Version,
    pub sha256: String,
    pub size: u64,
    pub min_windows_build: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyError {
    BadSignature,
    BadManifest(&'static str),
    WrongSize,
    WrongHash,
    /// The manifest's version is not the release's tag (a signed manifest moved to another release).
    TagMismatch,
    NotNewer,
    WindowsTooOld(u32),
}

impl std::fmt::Display for VerifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VerifyError::BadSignature => write!(
                f,
                "the signature does not match App Hub's key (file not from the App Hub release)"
            ),
            VerifyError::BadManifest(m) => write!(f, "the release description is not valid ({m})"),
            VerifyError::WrongSize | VerifyError::WrongHash => {
                write!(f, "the downloaded file is not the signed one (cut off or changed)")
            }
            VerifyError::TagMismatch => write!(f, "the release description belongs to another version"),
            VerifyError::NotNewer => write!(f, "this version is not newer than the installed one"),
            VerifyError::WindowsTooOld(b) => write!(f, "this version needs Windows build {b} or later"),
        }
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if !s.len().is_multiple_of(2) || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

pub fn sha256(data: &[u8]) -> String {
    apphub_win::hash::sha256(data).map(|h| hex(&h)).unwrap_or_default()
}

/// The manifest text the signing tool writes (fixed key order, no spaces, trailing newline).
pub fn render(version: &str, exe: &[u8], min_windows_build: u32) -> String {
    format!(
        "{{\"name\":\"AppHub\",\"version\":\"{version}\",\"sha256\":\"{}\",\"size\":{},\"min_windows_build\":{min_windows_build}}}\n",
        sha256(exe),
        exe.len()
    )
}

/// Signature check only (strict Ed25519: rejects malleable signatures and weak keys).
pub fn check_signature(manifest: &[u8], sig_text: &[u8], public_key: &[u8; 32]) -> Result<(), VerifyError> {
    let key = PublicKey::from_slice(public_key).map_err(|_| VerifyError::BadSignature)?;
    let sig = std::str::from_utf8(sig_text)
        .ok()
        .and_then(unhex)
        .and_then(|b| Signature::from_slice(&b).ok())
        .ok_or(VerifyError::BadSignature)?;
    // ed25519-compact rejects non-canonical signatures and small-order keys.
    key.verify(manifest, &sig).map_err(|_| VerifyError::BadSignature)
}

/// Parses a manifest whose signature already passed.
pub fn parse(manifest: &[u8]) -> Result<Manifest, VerifyError> {
    let text = std::str::from_utf8(manifest).map_err(|_| VerifyError::BadManifest("not text"))?;
    let j = json::parse(text).map_err(|_| VerifyError::BadManifest("not JSON"))?;
    if j.get("name").and_then(Json::str) != Some("AppHub") {
        return Err(VerifyError::BadManifest("name"));
    }
    let version = j
        .get("version")
        .and_then(Json::str)
        .and_then(Version::parse)
        .ok_or(VerifyError::BadManifest("version"))?;
    let sha256 = j
        .get("sha256")
        .and_then(Json::str)
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
        .ok_or(VerifyError::BadManifest("sha256"))?
        .to_string();
    let num = |k: &'static str, max: f64| match j.get(k) {
        Some(Json::Num(n)) if *n >= 0.0 && *n <= max && n.fract() == 0.0 => Ok(*n as u64),
        _ => Err(VerifyError::BadManifest(k)),
    };
    let size = num("size", MAX_EXE as f64)?;
    let min_windows_build = num("min_windows_build", 1_000_000.0)? as u32;
    Ok(Manifest {
        version,
        sha256,
        size,
        min_windows_build,
    })
}

/// Full check of one release: signature, manifest, exe bytes, tag (`v` + version, when known), newer than
/// `current`, and the Windows build.
pub fn verify(
    manifest: &[u8],
    sig: &[u8],
    exe: &[u8],
    public_key: &[u8; 32],
    tag: Option<&str>,
    current: &Version,
    windows_build: u32,
) -> Result<Manifest, VerifyError> {
    check_signature(manifest, sig, public_key)?;
    let m = parse(manifest)?;
    if let Some(t) = tag
        && t.strip_prefix('v') != Some(&m.version.to_string())
    {
        return Err(VerifyError::TagMismatch);
    }
    if exe.len() as u64 != m.size {
        return Err(VerifyError::WrongSize);
    }
    if sha256(exe) != m.sha256 {
        return Err(VerifyError::WrongHash);
    }
    if m.version <= *current {
        return Err(VerifyError::NotNewer);
    }
    if windows_build < m.min_windows_build {
        return Err(VerifyError::WindowsTooOld(m.min_windows_build));
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    const SEED: [u8; 32] = [7; 32];

    fn signed(version: &str, exe: &[u8]) -> (Vec<u8>, Vec<u8>, [u8; 32]) {
        let sk = SigningKey::from_bytes(&SEED);
        let m = render(version, exe, 22000).into_bytes();
        let sig = hex(&sk.sign(&m).to_bytes()).into_bytes();
        (m, sig, sk.verifying_key().to_bytes())
    }

    fn cur() -> Version {
        Version::parse("0.0.1-test").unwrap()
    }

    #[test]
    fn good_release_passes() {
        let exe = b"MZ new exe".to_vec();
        let (m, s, k) = signed("0.0.2-test", &exe);
        let got = verify(&m, &s, &exe, &k, Some("v0.0.2-test"), &cur(), 26300).unwrap();
        assert_eq!(got.version.to_string(), "0.0.2-test");
        assert_eq!(got.size, exe.len() as u64);
    }

    #[test]
    fn bad_signature_or_other_key_fails() {
        let exe = b"MZ".to_vec();
        let (m, mut s, k) = signed("0.0.2-test", &exe);
        s[0] = if s[0] == b'0' { b'1' } else { b'0' };
        assert_eq!(
            verify(&m, &s, &exe, &k, None, &cur(), 26300),
            Err(VerifyError::BadSignature)
        );
        let (m, s, _) = signed("0.0.2-test", &exe);
        let other = SigningKey::from_bytes(&[9; 32]).verifying_key().to_bytes();
        assert_eq!(
            verify(&m, &s, &exe, &other, None, &cur(), 26300),
            Err(VerifyError::BadSignature)
        );
        assert_eq!(
            verify(&m, b"zz", &exe, &other, None, &cur(), 26300),
            Err(VerifyError::BadSignature)
        );
    }

    #[test]
    fn tampered_manifest_fails_signature() {
        let exe = b"MZ".to_vec();
        let (m, s, k) = signed("0.0.2-test", &exe);
        let t = String::from_utf8(m)
            .unwrap()
            .replace("0.0.2-test", "9.9.9")
            .into_bytes();
        assert_eq!(
            verify(&t, &s, &exe, &k, None, &cur(), 26300),
            Err(VerifyError::BadSignature)
        );
    }

    #[test]
    fn wrong_bytes_fail() {
        let exe = b"MZ original".to_vec();
        let (m, s, k) = signed("0.0.2-test", &exe);
        assert_eq!(
            verify(&m, &s, b"MZ original!", &k, None, &cur(), 26300),
            Err(VerifyError::WrongSize)
        );
        assert_eq!(
            verify(&m, &s, b"MZ origina!", &k, None, &cur(), 26300),
            Err(VerifyError::WrongHash)
        );
        assert_eq!(
            verify(&m, &s, b"MZ origi", &k, None, &cur(), 26300),
            Err(VerifyError::WrongSize)
        );
    }

    #[test]
    fn older_same_moved_or_too_new_windows_fail() {
        let exe = b"MZ".to_vec();
        let (m, s, k) = signed("0.0.1-test", &exe);
        assert_eq!(
            verify(&m, &s, &exe, &k, None, &cur(), 26300),
            Err(VerifyError::NotNewer)
        );
        let (m, s, k) = signed("0.0.0", &exe);
        assert_eq!(
            verify(&m, &s, &exe, &k, None, &cur(), 26300),
            Err(VerifyError::NotNewer)
        );
        let (m, s, k) = signed("0.0.2-test", &exe);
        assert_eq!(
            verify(&m, &s, &exe, &k, Some("v0.0.3"), &cur(), 26300),
            Err(VerifyError::TagMismatch)
        );
        assert_eq!(
            verify(&m, &s, &exe, &k, None, &cur(), 19045),
            Err(VerifyError::WindowsTooOld(22000))
        );
    }

    #[test]
    fn hex_round_trip_and_limits() {
        assert_eq!(unhex(&hex(&[0, 255, 16])), Some(vec![0, 255, 16]));
        assert_eq!(unhex("abc"), None);
        assert_eq!(unhex("zz"), None);
        assert_eq!(unhex(" 0a\n"), Some(vec![10]));
    }
}
