//! What a release binary links against, read from the builder's own report on it
//! and held to what the release promises.

use crate::provider::target::Target;
use crate::release::record::Linkage;

/// The lowest glibc a Linux release binary may require.
///
/// 2.35 is Ubuntu 22.04, which is what the builder image is. Anything higher
/// means the binary was linked somewhere else and will refuse to start on the
/// distributions this floor exists to cover.
pub const GLIBC_FLOOR: (u32, u32) = (2, 35);

/// The shared libraries a Linux release binary is expected to name.
///
/// X11, xcb, xkbcommon and EGL are `dlopen`ed by winit and glutin rather than
/// linked, so they are deliberately not here: a binary that named them at link
/// time would refuse to start on a machine with no display at all, which is
/// where the `render` subcommand runs.
pub const EXPECTED_NEEDED: [&str; 4] = [
    "libc.so.6",
    "libm.so.6",
    "libgcc_s.so.1",
    "libfontconfig.so.1",
];

/// The Windows runtime DLLs a static C runtime means the binary does not import.
pub const FORBIDDEN_IMPORTS: [&str; 2] = ["vcruntime140.dll", "msvcp140.dll"];

/// The shared libraries `readelf -d` reported as `NEEDED`.
pub fn parse_needed(text: &str) -> Vec<String> {
    text.lines()
        .filter(|line| line.contains("(NEEDED)"))
        .filter_map(|line| {
            let start = line.find('[')?;
            let end = line[start..].find(']')? + start;
            Some(line[start + 1..end].trim().to_owned())
        })
        .collect()
}

/// The highest `GLIBC_x.y` symbol version the binary imports, which is the
/// oldest glibc it can run against.
pub fn parse_glibc_floor(text: &str) -> Option<(u32, u32)> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
        .filter_map(|token| token.strip_prefix("GLIBC_"))
        .filter_map(|version| {
            let mut parts = version.split('.');
            let major = parts.next()?.parse().ok()?;
            let minor = parts.next()?.parse().ok()?;
            Some((major, minor))
        })
        .max()
}

/// The DLLs `dumpbin /dependents` listed.
pub fn parse_dependents(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| {
            line.len() > 4 && line.to_ascii_lowercase().ends_with(".dll") && !line.contains(' ')
        })
        .map(std::borrow::ToOwned::to_owned)
        .collect()
}

/// Read `deps.txt` and decide whether the binary is the one this command
/// promises.
///
/// The whole point of the file: the two claims a release binary makes are about
/// its own linkage, and neither can be observed by running it. A Windows guest
/// with the redistributable installed runs a dynamically linked binary
/// perfectly, and a Linux binary with too high a floor runs fine on the machine
/// that built it.
pub fn check_linkage(target: Target, deps: &str) -> Result<Linkage, String> {
    match target {
        Target::Linux => {
            let needed = parse_needed(deps);
            if needed.is_empty() {
                return Err(
                    "deps.txt lists no NEEDED libraries, so the builder did not \
                            read the binary it built"
                        .to_owned(),
                );
            }
            let mut unexpected: Vec<&String> = needed
                .iter()
                .filter(|lib| !EXPECTED_NEEDED.contains(&lib.as_str()))
                .collect();
            unexpected.sort();
            if !unexpected.is_empty() {
                return Err(format!(
                    "the binary links libraries this port does not use: {}. \
                     The expected set is {}, and anything else is a dependency a \
                     user would have to install.",
                    unexpected
                        .iter()
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                    EXPECTED_NEEDED.join(", ")
                ));
            }
            let floor = parse_glibc_floor(deps).ok_or_else(|| {
                "deps.txt names no GLIBC_ symbol version, so the glibc floor cannot \
                 be read"
                    .to_owned()
            })?;
            if floor > GLIBC_FLOOR {
                return Err(format!(
                    "the binary requires glibc {}.{}, above the {}.{} floor this \
                     builder exists to give it: it would refuse to start on the \
                     distributions the floor covers",
                    floor.0, floor.1, GLIBC_FLOOR.0, GLIBC_FLOOR.1
                ));
            }
            Ok(Linkage {
                needed,
                glibc_floor: Some(format!("{}.{}", floor.0, floor.1)),
                imports: Vec::new(),
                crt_static: None,
            })
        }
        Target::Windows => {
            let imports = parse_dependents(deps);
            if imports.is_empty() {
                return Err(
                    "deps.txt lists no imported DLLs, so the builder did not read \
                            the binary it built"
                        .to_owned(),
                );
            }
            let found: Vec<&str> = FORBIDDEN_IMPORTS
                .into_iter()
                .filter(|dll| {
                    imports
                        .iter()
                        .any(|import| import.eq_ignore_ascii_case(dll))
                })
                .collect();
            if !found.is_empty() {
                return Err(format!(
                    "the binary imports {}, so it needs the Visual C++ \
                     redistributable on every machine that runs it. The static C \
                     runtime in .cargo/config.toml is what stops that.",
                    found.join(" and ")
                ));
            }
            Ok(Linkage {
                needed: Vec::new(),
                glibc_floor: None,
                imports,
                crt_static: Some(true),
            })
        }
    }
}

/// One line about what the linkage check found.
pub fn linkage_summary(target: Target, linkage: &Linkage) -> String {
    match target {
        Target::Linux => format!(
            "glibc {} and {}",
            linkage.glibc_floor.as_deref().unwrap_or("unknown"),
            linkage.needed.join(", ")
        ),
        Target::Windows => format!(
            "{} imports, none of them the Visual C++ runtime",
            linkage.imports.len()
        ),
    }
}

/// What a machine needs to run the artifact.
pub fn runtime_requirements(target: Target) -> String {
    match target {
        Target::Windows => "it needs Windows 10 or later and nothing else: the C runtime is \
                            linked in, so there is no redistributable to install"
            .to_owned(),
        Target::Linux => format!(
            "it needs glibc {}.{} or newer and fontconfig, which is Ubuntu 22.04 and \
             everything since; X11, xcb, xkbcommon and EGL are opened at run time \
             rather than linked",
            GLIBC_FLOOR.0, GLIBC_FLOOR.1
        ),
    }
}

#[cfg(test)]
mod tests;
