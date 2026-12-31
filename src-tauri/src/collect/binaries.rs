//! The bundled Velociraptor collectors, shipped gzipped.

use super::artifacts::Os;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

pub const VERSION: &str = "0.77.6";

/// Larger than any collector; stops a damaged file from filling memory.
const MAX_UNPACKED_BYTES: u64 = 400 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    LinuxX64,
    LinuxArm64,
    WindowsX64,
    MacX64,
    MacArm64,
}

impl Platform {
    pub const ALL: [Self; 5] = [
        Self::LinuxX64,
        Self::LinuxArm64,
        Self::WindowsX64,
        Self::MacX64,
        Self::MacArm64,
    ];

    /// From `uname -sm`. Windows targets are identified separately.
    pub fn from_uname(output: &str) -> Option<Self> {
        match output.split_whitespace().collect::<Vec<_>>()[..] {
            ["Linux", "x86_64"] => Some(Self::LinuxX64),
            ["Linux", "aarch64" | "arm64"] => Some(Self::LinuxArm64),
            ["Darwin", "x86_64"] => Some(Self::MacX64),
            ["Darwin", "arm64"] => Some(Self::MacArm64),
            _ => None,
        }
    }

    pub fn os(self) -> Os {
        match self {
            Self::LinuxX64 | Self::LinuxArm64 => Os::Linux,
            Self::WindowsX64 => Os::Windows,
            Self::MacX64 | Self::MacArm64 => Os::MacOs,
        }
    }

    pub fn file_name(self) -> String {
        let asset = match self {
            Self::LinuxX64 => "linux-amd64-musl",
            Self::LinuxArm64 => "linux-arm64",
            Self::WindowsX64 => "windows-amd64.exe",
            Self::MacX64 => "darwin-amd64",
            Self::MacArm64 => "darwin-arm64",
        };
        format!("velociraptor-v{VERSION}-{asset}.gz")
    }
}

/// An unpacked collector and the hash the uploaded copy must match.
#[derive(Debug)]
pub struct Collector {
    pub bytes: Vec<u8>,
    pub sha256: String,
}

pub fn load(dir: &Path, platform: Platform) -> Result<Collector, String> {
    let name = platform.file_name();
    let file = std::fs::File::open(dir.join(&name))
        .map_err(|e| format!("The collector {name} is not available: {e}"))?;
    let mut bytes = Vec::new();
    flate2::read::GzDecoder::new(file)
        .take(MAX_UNPACKED_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("The collector {name} is damaged: {e}"))?;
    let sha256 = hex::encode(Sha256::digest(&bytes));
    Ok(Collector { bytes, sha256 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn recognises_the_systems_a_collector_is_shipped_for() {
        use Platform::*;
        for (uname, platform) in [
            ("Linux x86_64\n", LinuxX64),
            ("Linux aarch64", LinuxArm64),
            ("Linux arm64", LinuxArm64),
            ("Darwin x86_64", MacX64),
            ("Darwin arm64", MacArm64),
        ] {
            assert_eq!(Platform::from_uname(uname), Some(platform), "{uname}");
        }
        for uname in [
            "Linux armv7l",
            "Linux i686",
            "FreeBSD amd64",
            "",
            "rm -rf /",
        ] {
            assert_eq!(Platform::from_uname(uname), None, "{uname}");
        }
    }

    fn gz(dir: &std::path::Path, platform: Platform, body: &[u8]) {
        let file = std::fs::File::create(dir.join(platform.file_name())).unwrap();
        let mut out = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
        out.write_all(body).unwrap();
        out.finish().unwrap();
    }

    #[test]
    fn unpacks_the_bundled_collector_with_its_hash() {
        let dir = tempfile::tempdir().unwrap();
        gz(dir.path(), Platform::LinuxX64, b"binary");
        let collector = load(dir.path(), Platform::LinuxX64).unwrap();
        assert_eq!(collector.bytes, b"binary");
        assert_eq!(
            collector.sha256,
            "9a3a45d01531a20e89ac6ae10b0b0beb0492acd7216a368aa062d1a5fecaf9cd"
        );
    }

    #[test]
    fn a_missing_or_damaged_collector_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let missing = load(dir.path(), Platform::MacArm64).unwrap_err();
        assert!(missing.contains("darwin-arm64"), "{missing}");
        std::fs::write(dir.path().join(Platform::MacArm64.file_name()), "junk").unwrap();
        assert!(load(dir.path(), Platform::MacArm64).is_err());
    }

    #[test]
    fn names_match_what_the_download_script_fetches() {
        let script = include_str!("../../../scripts/download-velociraptor.sh");
        assert!(script.contains(&format!("VERSION=\"{VERSION}\"")));
        for platform in Platform::ALL {
            let asset = platform
                .file_name()
                .replace(&format!("velociraptor-v{VERSION}-"), "");
            assert!(script.contains(&format!(" {asset}\n")), "{asset}");
        }
    }
}
