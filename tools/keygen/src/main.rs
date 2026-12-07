//! Release signing tool (never shipped in AppHub.exe).
//!
//! keygen new <secret-file>                 new key: seed hex into <secret-file> (must not exist), public key printed
//! keygen manifest <exe> <version> <out>    writes AppHub.manifest.json for <exe>
//! keygen sign <manifest> <sig-out>         signs with the seed hex in env APPHUB_SIGNING_KEY; refuses a key that
//!                                          does not match the public key built into AppHub
//! keygen verify <folder> [tag]             checks a release folder exactly as AppHub does (version check skipped)
#![forbid(unsafe_code)]

use apphub_selfupdate::manifest::{self, hex, unhex};
use apphub_selfupdate::{PUBLIC_KEY_HEX, public_key, release};
use ed25519_dalek::{Signer, SigningKey};
use std::io::Write;
use std::process::ExitCode;

fn seed_from(text: &str) -> Result<[u8; 32], String> {
    unhex(text)
        .and_then(|b| <[u8; 32]>::try_from(b.as_slice()).ok())
        .ok_or_else(|| "signing key must be 64 hex characters".to_string())
}

fn run(args: &[String]) -> Result<(), String> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["new", file] => {
            let mut seed = [0u8; 32];
            if !apphub_win::random::fill(&mut seed) {
                return Err("Windows random generator failed".into());
            }
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(file)
                .map_err(|e| format!("{file}: {e} (it must not exist yet)"))?;
            f.write_all(hex(&seed).as_bytes()).map_err(|e| e.to_string())?;
            let public = SigningKey::from_bytes(&seed).verifying_key().to_bytes();
            println!("public key: {}", hex(&public));
            Ok(())
        }
        ["manifest", exe, version, out] => {
            if apphub_selfupdate::version::Version::parse(version).is_none() {
                return Err(format!("bad version {version:?}"));
            }
            let bytes = std::fs::read(exe).map_err(|e| format!("{exe}: {e}"))?;
            if bytes.len() > manifest::MAX_EXE || !bytes.starts_with(b"MZ") {
                return Err(format!("{exe}: not an AppHub exe"));
            }
            std::fs::write(out, manifest::render(version, &bytes, 22000)).map_err(|e| format!("{out}: {e}"))?;
            Ok(())
        }
        ["sign", manifest_file, out] => {
            let secret =
                std::env::var("APPHUB_SIGNING_KEY").map_err(|_| "APPHUB_SIGNING_KEY is not set".to_string())?;
            let sk = SigningKey::from_bytes(&seed_from(&secret)?);
            if hex(&sk.verifying_key().to_bytes()) != PUBLIC_KEY_HEX {
                return Err("APPHUB_SIGNING_KEY does not match the public key built into AppHub".into());
            }
            let m = std::fs::read(manifest_file).map_err(|e| format!("{manifest_file}: {e}"))?;
            manifest::parse(&m).map_err(|e| format!("{manifest_file}: {e}"))?;
            let sig = hex(&sk.sign(&m).to_bytes());
            std::fs::write(out, format!("{sig}\n")).map_err(|e| format!("{out}: {e}"))?;
            manifest::check_signature(&m, sig.as_bytes(), &public_key()).map_err(|e| e.to_string())?;
            Ok(())
        }
        ["verify", dir, rest @ ..] if rest.len() <= 1 => {
            let d = std::path::Path::new(dir);
            let read = |n: &str| std::fs::read(d.join(n)).map_err(|e| format!("{n}: {e}"));
            let (m, s, exe) = (read(release::MANIFEST)?, read(release::SIG)?, read(release::EXE)?);
            let zero = apphub_selfupdate::version::Version {
                nums: [0, 0, 0],
                pre: Some("0".into()),
            };
            let got = manifest::verify(&m, &s, &exe, &public_key(), rest.first().copied(), &zero, u32::MAX)
                .map_err(|e| e.to_string())?;
            println!("ok: {} ({} bytes, sha256 {})", got.version, got.size, got.sha256);
            Ok(())
        }
        _ => Err(
            "usage: keygen new <file> | manifest <exe> <version> <out> | sign <manifest> <out> | verify <folder> [tag]"
                .into(),
        ),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("keygen: {e}");
            ExitCode::FAILURE
        }
    }
}
