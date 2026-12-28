use super::*;

/// A bundle has three platforms and a guest two, and the conversion runs
/// one way only, which is what keeps `dist.rs` exhaustive without a macOS
/// arm that could never be reached.
#[test]
fn a_platform_names_itself_and_a_guest_target_becomes_one() {
    assert_eq!(Platform::Windows.slug(), "windows");
    assert_eq!(Platform::Linux.slug(), "linux");
    assert_eq!(Platform::MacOs.slug(), "macos");
    assert_eq!(Platform::MacOs.to_string(), "macos");
    for platform in Platform::ALL {
        assert_ne!(platform.slug(), "");
    }
    for target in Target::ALL {
        assert_eq!(Platform::from(target).slug(), target.slug());
    }
    // And the host is one of them, on every platform this tree builds for.
    assert!(Platform::host().is_some());
}

fn pe_header(machine: u16) -> Vec<u8> {
    let mut bytes = vec![0; 0x90];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
    bytes[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
    bytes
}

fn elf_header(machine: u16) -> Vec<u8> {
    let mut bytes = vec![0; 64];
    bytes[..4].copy_from_slice(b"\x7fELF");
    bytes[4] = 2;
    bytes[5] = 1;
    bytes[18..20].copy_from_slice(&machine.to_le_bytes());
    bytes
}

fn macho_header(cpu: u32) -> Vec<u8> {
    let mut bytes = vec![0; 32];
    bytes[..4].copy_from_slice(&0xFEED_FACFu32.to_le_bytes());
    bytes[4..8].copy_from_slice(&cpu.to_le_bytes());
    bytes
}

#[test]
fn the_platform_and_architecture_come_out_of_the_binarys_header() {
    let cases = [
        (pe_header(0x8664), Platform::Windows, Arch::X86_64),
        (pe_header(0xAA64), Platform::Windows, Arch::Aarch64),
        (elf_header(62), Platform::Linux, Arch::X86_64),
        (elf_header(183), Platform::Linux, Arch::Aarch64),
        (macho_header(0x0100_0007), Platform::MacOs, Arch::X86_64),
        (macho_header(0x0100_000C), Platform::MacOs, Arch::Aarch64),
    ];
    for (bytes, platform, arch) in cases {
        assert_eq!(Arch::of_binary(&bytes), Ok((platform, arch)));
    }
}

#[test]
fn a_binary_that_is_not_one_thin_known_architecture_is_refused() {
    let universal = 0xCAFE_BABEu32.to_be_bytes();
    assert!(
        Arch::of_binary(&universal)
            .unwrap_err()
            .contains("universal")
    );
    assert!(Arch::of_binary(&pe_header(0x014C)).is_err());
    assert!(Arch::of_binary(&elf_header(40)).is_err());
    assert!(Arch::of_binary(b"#!/bin/sh\n").is_err());
    assert!(Arch::of_binary(b"MZ").is_err());
    assert!(Arch::of_binary(&[]).is_err());
}

/// The xtask binary running this test is a real executable of this host's
/// own platform and architecture.
#[test]
fn the_running_binary_reads_as_this_host() {
    let exe = std::env::current_exe().expect("the test binary");
    let (platform, arch) = Arch::of(&exe).expect("a readable header");
    assert_eq!(Some(platform), Platform::host());
    assert_eq!(arch.slug(), std::env::consts::ARCH);
}
