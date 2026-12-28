use super::*;

const READELF: &str = "Dynamic section at offset 0x2d1000 contains 27 entries:\n\
     \x20 Tag        Type                         Name/Value\n\
     \x20 0x0000000000000001 (NEEDED)             Shared library: [libfontconfig.so.1]\n\
     \x20 0x0000000000000001 (NEEDED)             Shared library: [libgcc_s.so.1]\n\
     \x20 0x0000000000000001 (NEEDED)             Shared library: [libm.so.6]\n\
     \x20 0x0000000000000001 (NEEDED)             Shared library: [libc.so.6]\n\
     \x20 0x000000000000000c (INIT)               0x1e000\n";

const OBJDUMP: &str = "DYNAMIC SYMBOL TABLE:\n\
     0000000000000000      DF *UND*  0000000000000000  GLIBC_2.2.5 memcpy\n\
     0000000000000000      DF *UND*  0000000000000000  GLIBC_2.34  pthread_create\n\
     0000000000000000      DF *UND*  0000000000000000  GLIBC_2.35  __libc_start_main\n\
     0000000000000000      DF *UND*  0000000000000000  GCC_3.0     _Unwind_Resume\n";

#[test]
fn the_linux_linkage_is_read_out_of_the_builders_own_report() {
    let deps = format!("== readelf -d\n{READELF}== objdump -T\n{OBJDUMP}");
    let linkage = check_linkage(Target::Linux, &deps).expect("the expected linkage");
    assert_eq!(linkage.glibc_floor.as_deref(), Some("2.35"));
    assert_eq!(linkage.needed.len(), 4);
    for expected in EXPECTED_NEEDED {
        assert!(linkage.needed.iter().any(|n| n == expected), "{expected}");
    }
    assert_eq!(linkage.crt_static, None);
}

#[test]
fn a_glibc_floor_above_the_builders_is_refused() {
    let deps = format!("{READELF}DYNAMIC SYMBOL TABLE:\n  GLIBC_2.38 statx\n  GLIBC_2.35 x\n");
    let err = check_linkage(Target::Linux, &deps).unwrap_err();
    assert!(err.contains("glibc 2.38"), "{err}");
    assert!(err.contains("2.35 floor"), "{err}");
}

#[test]
fn a_library_the_port_does_not_use_is_refused_by_name() {
    let deps = format!(
        "{READELF}   0x0000000000000001 (NEEDED)  Shared library: [libX11.so.6]\n\
         DYNAMIC SYMBOL TABLE:\n  GLIBC_2.35 x\n"
    );
    let err = check_linkage(Target::Linux, &deps).unwrap_err();
    assert!(err.contains("libX11.so.6"), "{err}");
}

#[test]
fn an_empty_report_is_a_builder_that_did_not_look_rather_than_a_pass() {
    for target in Target::ALL {
        let err = check_linkage(target, "nothing here\n").unwrap_err();
        assert!(err.contains("did not read the binary"), "{target}: {err}");
    }
}

const DUMPBIN: &str = "Microsoft (R) COFF/PE Dumper Version 14.44.35207.0\n\
     Copyright (C) Microsoft Corporation.  All rights reserved.\n\
     \n\
     Dump of file sunlit-earth.exe\n\
     \n\
     File Type: EXECUTABLE IMAGE\n\
     \n\
     \x20 Image has the following dependencies:\n\
     \n\
     \x20   KERNEL32.dll\n\
     \x20   ADVAPI32.dll\n\
     \x20   d3d12.dll\n\
     \n\
     \x20 Summary\n\
     \n\
     \x20     1000 .data\n";

/// The claim a Windows release binary makes is about its own imports, and it
/// cannot be checked by running it: a guest with the redistributable
/// installed runs a dynamically linked binary perfectly well.
#[test]
fn the_windows_linkage_proves_the_static_runtime_on_the_artifact() {
    let linkage = check_linkage(Target::Windows, DUMPBIN).expect("no runtime imports");
    assert_eq!(linkage.crt_static, Some(true));
    assert!(linkage.imports.iter().any(|i| i == "KERNEL32.dll"));
    assert!(!linkage.imports.iter().any(|i| i.contains("Summary")));
    assert!(linkage.glibc_floor.is_none());

    for dll in FORBIDDEN_IMPORTS {
        let with = format!("{DUMPBIN}    {dll}\n");
        let err = check_linkage(Target::Windows, &with).unwrap_err();
        assert!(err.contains(dll), "{err}");
        assert!(
            err.contains("crt-static") || err.contains("static C runtime"),
            "{err}"
        );
    }
    // Windows spells its own DLLs in whatever case it feels like.
    let shouty = DUMPBIN.replace("d3d12.dll", "VCRUNTIME140.DLL");
    assert!(check_linkage(Target::Windows, &shouty).is_err());
}

#[test]
fn what_the_artifact_needs_to_run_is_stated_per_target() {
    let windows = runtime_requirements(Target::Windows);
    assert!(windows.contains("Windows 10"), "{windows}");
    assert!(windows.contains("no redistributable"), "{windows}");
    let linux = runtime_requirements(Target::Linux);
    assert!(linux.contains("2.35"), "{linux}");
    assert!(linux.contains("fontconfig"), "{linux}");
}
