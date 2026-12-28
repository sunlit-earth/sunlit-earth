use super::*;

#[test]
fn command_rendering_is_the_key_tests_match_on() {
    let cmd = Cmd::new("qemu-system-x86_64").args(["-m", "4096"]);
    assert_eq!(cmd.display(), "qemu-system-x86_64 -m 4096");
}

#[test]
fn stdin_is_data_rather_than_part_of_the_command() {
    // The distinction matters: a payload too large for a command line goes
    // here instead, and nothing about it is parsed as code.
    let cmd = Cmd::new("powershell.exe")
        .arg("-Command")
        .stdin("a payload");
    assert_eq!(cmd.stdin.as_deref(), Some("a payload"));
    assert!(!cmd.display().contains("a payload"), "{}", cmd.display());
}

#[test]
fn a_process_identity_is_read_out_of_the_csv_form_of_tasklist() {
    let hit = "\"qemu-system-x86_64.exe\",\"4242\",\"Console\",\"1\",\"1,234,567 K\"";
    let identity = parse_tasklist_csv(hit, 4242).expect("found");
    assert_eq!(identity.image, "qemu-system-x86_64.exe");
    assert_eq!(identity.command_line, None);
    assert_eq!(parse_tasklist_csv(hit, 42), None);
}

#[test]
fn a_tasklist_miss_is_not_a_process() {
    // A miss is not an error exit; it is a sentence on stdout, so the exit
    // code cannot be trusted and the pid has to be looked for.
    let miss = "INFO: No tasks are running which match the specified criteria.";
    assert_eq!(parse_tasklist_csv(miss, 4242), None);
    assert_eq!(parse_tasklist_csv("", 4242), None);
}

#[test]
fn a_pid_that_only_appears_inside_another_number_is_not_a_match() {
    let other = "\"qemu-system-x86_64.exe\",\"42425\",\"Console\",\"1\",\"1,234 K\"";
    assert_eq!(parse_tasklist_csv(other, 4242), None);
}

#[test]
fn an_image_name_matches_through_both_ways_it_is_spelled_differently() {
    assert!(image_matches("qemu-system-x86_64", "qemu-system-x86_64"));
    // Windows appends the extension.
    assert!(image_matches(
        "qemu-system-x86_64.exe",
        "qemu-system-x86_64"
    ));
    // Linux truncates /proc/<pid>/comm to 15 characters.
    assert!(image_matches("qemu-system-x86", "qemu-system-x86_64"));
    assert!(image_matches(
        " qemu-system-x86 
",
        "qemu-system-x86_64"
    ));

    assert!(!image_matches("bash", "qemu-system-x86_64"));
    assert!(!image_matches("qemu-img", "qemu-system-x86_64"));
    // A short prefix is not evidence of a truncated name.
    assert!(!image_matches("qemu", "qemu-system-x86_64"));
    assert!(!image_matches("", "qemu-system-x86_64"));
}

#[cfg(windows)]
#[test]
fn path_lookup_applies_pathext_on_windows() {
    let exists = |p: &Path| {
        p.to_string_lossy()
            .eq_ignore_ascii_case(r"C:\qemu\qemu-img.exe")
    };
    let found = find_on_path(
        "qemu-img",
        Some(r"C:\missing;C:\qemu"),
        Some(".COM;.EXE;.CMD"),
        true,
        &exists,
    );
    assert_eq!(found, Some(PathBuf::from(r"C:\qemu\qemu-img.exe")));
}

#[test]
fn path_lookup_on_unix_takes_the_first_hit_and_no_extension() {
    let exists = |p: &Path| p == Path::new("/usr/bin/ssh");
    assert_eq!(
        find_on_path("ssh", Some("/opt/bin:/usr/bin"), None, false, &exists),
        Some(PathBuf::from("/usr/bin/ssh"))
    );
    assert_eq!(
        find_on_path("ssh", Some("/opt/bin"), None, false, &exists),
        None
    );
}

#[test]
fn path_lookup_accepts_an_explicit_path_and_skips_the_search() {
    let exists = |p: &Path| p == Path::new("/opt/qemu/bin/qemu-img");
    assert_eq!(
        find_on_path(
            "/opt/qemu/bin/qemu-img",
            Some("/usr/bin"),
            None,
            false,
            &exists
        ),
        Some(PathBuf::from("/opt/qemu/bin/qemu-img"))
    );
    assert_eq!(
        find_on_path(
            "/opt/qemu/bin/missing",
            Some("/usr/bin"),
            None,
            false,
            &exists
        ),
        None
    );
}

// Windows path semantics: off Windows, `Path` treats a drive-qualified
// path as a single component, and this code only ever runs on a
// Windows host anyway.
#[cfg(windows)]
#[test]
fn path_lookup_survives_empty_and_quoted_entries() {
    let exists = |p: &Path| p == Path::new(r"C:\Program Files\qemu\qemu-img.exe");
    let found = find_on_path(
        "qemu-img",
        Some(r#";"C:\Program Files\qemu";"#),
        Some(".EXE"),
        true,
        &exists,
    );
    assert_eq!(
        found,
        Some(PathBuf::from(r"C:\Program Files\qemu\qemu-img.exe"))
    );
}

#[test]
fn powershell_scripts_travel_base64_encoded() {
    let cmd = powershell("Get-CimInstance Win32_ComputerSystem");
    assert_eq!(cmd.program, "powershell.exe");
    assert!(cmd.args.contains(&"-NonInteractive".to_owned()));
    assert!(cmd.args.contains(&"-EncodedCommand".to_owned()));
    // Nothing is expected on stdin, which is what stopped working.
    assert_eq!(cmd.stdin, None);
    let script = cmd.script.expect("the plaintext travels with the command");
    assert!(script.contains("Get-CimInstance"));
    assert!(script.contains("OutputEncoding"));
    assert!(
        script.starts_with("try {"),
        "the encoding line must not be able to kill the script"
    );
    let encoded = cmd.args.last().expect("the encoded script is last");
    assert_eq!(encode_command(&script), *encoded);
}

#[test]
fn the_encoder_produces_utf16le_base64() {
    // What `powershell -EncodedCommand` expects, checked against a value
    // small enough to verify by hand: 'hi' is 68 00 69 00.
    assert_eq!(encode_command("hi"), "aABpAA==");
    assert_eq!(encode_command(""), "");
    assert_eq!(encode_command("a"), "YQA=");
    assert_eq!(encode_command("abc"), "YQBiAGMA");
}

#[test]
fn powershell_quoting_doubles_embedded_quotes() {
    assert_eq!(ps_quote("plain"), "'plain'");
    assert_eq!(ps_quote("it's"), "'it''s'");
    assert_eq!(ps_quote(r"C:\path with space"), r"'C:\path with space'");
}

#[test]
fn the_fake_runner_matches_on_a_fragment_and_records_calls() {
    use super::fake::FakeRunner;
    let runner = FakeRunner::new().on("Win32_ComputerSystem", CommandOutput::ok("{}"));
    let out = runner
        .capture(&powershell("Get-CimInstance Win32_ComputerSystem"))
        .expect("registered response");
    assert_eq!(out.stdout, "{}");
    assert_eq!(runner.calls().len(), 1);
    assert!(
        runner
            .capture(&Cmd::new("packer").arg("version"))
            .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    );
}
