//! The platforms and architectures a release is for, and how a binary's header
//! says which of them it is.

use std::fmt;
use std::path::Path;

use clap::ValueEnum;

use crate::provider::target::Target;

/// The platforms a bundle can be built for.
///
/// Not [`Target`], which names a guest this host can boot and has no macOS
/// variant to keep every `match` in `dist.rs` exhaustive. A bundle needs a
/// layout and an archive format, and those have the third case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, ValueEnum)]
pub enum Platform {
    Windows,
    Linux,
    /// Spelled the way the archives and the record spell it, rather than the
    /// `mac-os` clap would derive from the variant.
    #[value(name = "macos")]
    MacOs,
}

impl Platform {
    /// What this platform ships, in the order a run writes them.
    pub fn packages(self) -> &'static [Package] {
        match self {
            Self::Windows | Self::Linux => &[Package::Plain],
            Self::MacOs => &[Package::Plain, Package::App],
        }
    }

    /// All three, in the order reports list them.
    ///
    /// Only the tests walk the set; clap derives its own list for the flag.
    #[cfg(test)]
    pub const ALL: [Self; 3] = [Self::Windows, Self::Linux, Self::MacOs];

    /// The lowercase name in archive names, paths and records.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Linux => "linux",
            Self::MacOs => "macos",
        }
    }

    /// What this host is, which is the only platform whose bundle it can run.
    ///
    /// `None` on anything else, because a bundle is verified by rendering from
    /// it and nothing here emulates another operating system.
    pub fn host() -> Option<Self> {
        if cfg!(windows) {
            Some(Self::Windows)
        } else if cfg!(target_os = "linux") {
            Some(Self::Linux)
        } else if cfg!(target_os = "macos") {
            Some(Self::MacOs)
        } else {
            None
        }
    }
}

impl From<Target> for Platform {
    fn from(target: Target) -> Self {
        match target {
            Target::Windows => Self::Windows,
            Target::Linux => Self::Linux,
        }
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.slug())
    }
}

/// The instruction set a bundled binary is compiled for.
///
/// Read out of the binary's own header rather than passed in, so an archive
/// cannot be named for an architecture other than the one inside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Arch {
    X86_64,
    Aarch64,
}

impl Arch {
    #[cfg(test)]
    pub const ALL: [Self; 2] = [Self::X86_64, Self::Aarch64];

    /// The name in archive names and records, which is Rust's own spelling in
    /// a target triple.
    pub fn slug(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "aarch64",
        }
    }

    /// The platform and architecture a binary's header declares.
    ///
    /// PE for Windows, ELF for Linux and a thin 64-bit Mach-O for macOS. A
    /// universal Mach-O is refused rather than named for one of its slices:
    /// every archive holds exactly one architecture.
    pub fn of_binary(bytes: &[u8]) -> Result<(Platform, Self), String> {
        let u16_le = |at: usize| {
            bytes
                .get(at..at + 2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
        };
        let u32_le = |at: usize| {
            bytes
                .get(at..at + 4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        let truncated = || "the binary's header is truncated".to_owned();
        match bytes.get(..4).ok_or_else(truncated)? {
            [b'M', b'Z', ..] => {
                let pe = u32_le(0x3C).ok_or_else(truncated)? as usize;
                if bytes.get(pe..pe + 4) != Some(b"PE\0\0") {
                    return Err("an MZ header without a PE signature after it".to_owned());
                }
                match u16_le(pe + 4).ok_or_else(truncated)? {
                    0x8664 => Ok((Platform::Windows, Self::X86_64)),
                    0xAA64 => Ok((Platform::Windows, Self::Aarch64)),
                    other => Err(format!("a PE binary for machine type {other:#06x}")),
                }
            }
            [0x7F, b'E', b'L', b'F'] => {
                let machine = match bytes.get(5) {
                    Some(1) => u16_le(18),
                    Some(2) => bytes.get(18..20).map(|b| u16::from_be_bytes([b[0], b[1]])),
                    _ => return Err("an ELF binary of unknown byte order".to_owned()),
                };
                match machine.ok_or_else(truncated)? {
                    62 => Ok((Platform::Linux, Self::X86_64)),
                    183 => Ok((Platform::Linux, Self::Aarch64)),
                    other => Err(format!("an ELF binary for machine {other}")),
                }
            }
            [0xCF, 0xFA, 0xED, 0xFE] => match u32_le(4).ok_or_else(truncated)? {
                0x0100_0007 => Ok((Platform::MacOs, Self::X86_64)),
                0x0100_000C => Ok((Platform::MacOs, Self::Aarch64)),
                other => Err(format!("a Mach-O binary for CPU type {other:#010x}")),
            },
            [0xCA, 0xFE, 0xBA, 0xBE | 0xBF] => Err(
                "a universal Mach-O, which holds more than one architecture; bundle \
                 each slice on its own"
                    .to_owned(),
            ),
            _ => Err("not a PE, ELF or Mach-O binary".to_owned()),
        }
    }

    /// Read the header of the binary at `exe`.
    pub fn of(exe: &Path) -> Result<(Platform, Self), String> {
        use std::io::Read as _;
        let mut head = Vec::with_capacity(4096);
        std::fs::File::open(exe)
            .and_then(|file| file.take(4096).read_to_end(&mut head))
            .map_err(|e| format!("cannot read {}: {e}", exe.display()))?;
        Self::of_binary(&head).map_err(|why| format!("{}: {why}", exe.display()))
    }
}

impl fmt::Display for Arch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.slug())
    }
}

/// What a bundle is shaped like, which is not the same question as which
/// platform it is for.
///
/// macOS ships both: the `.app` a person double-clicks, and the plain layout
/// in a tarball, which is the one a tester unpacks in Terminal where `tar` sets
/// no quarantine attribute. The same binary is in both, so the linker's ad-hoc
/// signature travels inside the Mach-O either way and nothing is signed twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Package {
    /// One directory holding the executable with its textures beside it.
    Plain,
    /// `Sunlit Earth.app`, ad-hoc signed and zipped by Apple's own `ditto`.
    App,
}

impl Package {
    /// What tells this package's archive apart from the other one its platform
    /// ships, which on the release page is the only hint of which to download.
    /// Empty on a platform that ships one.
    pub fn suffix(self, platform: Platform) -> &'static str {
        match (self, platform) {
            (Self::App, _) => "-app",
            (Self::Plain, Platform::MacOs) => "-terminal",
            (Self::Plain, Platform::Windows | Platform::Linux) => "",
        }
    }
}

#[cfg(test)]
mod tests;
