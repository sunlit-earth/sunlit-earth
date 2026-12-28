use super::*;

/// No shipped guest script may carry a control character.
///
/// Found the expensive way while preparing the amendment. `finalize.ps1`
/// held a literal backspace, 0x08, where `\b` had been written into a path:
/// the file said `\EFI\Microsoft\Boot` and then a byte that made a terminal
/// print the next character over the last one, so it read as
/// `\EFI\Microsoft\Bootootmgfw.efi` and named a file that cannot exist.
///
/// A parser does not care: inside a double-quoted string a backspace is a
/// character like any other, so the `PowerShell` parse check passes it and
/// the fault only surfaces as a path that is not found, in a script that
/// runs forty minutes into an image build. This is the check of the same
/// kind as the failure.
#[test]
fn no_guest_script_carries_a_control_character() {
    let mut checked = 0;
    for script in windows_guest_scripts("ps1")
        .into_iter()
        .chain(windows_guest_scripts("cmd"))
        .chain(linux_guest_scripts())
    {
        let bytes = std::fs::read(&script).expect("readable");
        for (index, byte) in bytes.iter().enumerate() {
            assert!(
                !byte.is_ascii_control() || matches!(byte, b'\t' | b'\r' | b'\n'),
                "{} carries a {byte:#04x} control character at byte {index}, \
                 which is what an escape such as \\b in a path leaves behind",
                script.display()
            );
        }
        checked += 1;
    }
    assert!(checked >= 7, "only {checked} guest scripts checked");
}

#[test]
fn every_batch_file_the_windows_guest_runs_is_usable() {
    // There is no parser to borrow for a batch file, so this checks the
    // two things that actually go wrong with one. `cmd.exe` mishandles
    // LF-only parenthesized blocks, and both of these have one, so they
    // carry CRLF (enforced in .gitattributes) while everything else in the
    // repo is LF.
    let scripts = windows_guest_scripts("cmd");
    assert!(
        scripts.len() >= 2,
        "only {} batch files found",
        scripts.len()
    );
    for script in scripts {
        let bytes = std::fs::read(&script).expect("readable");
        let text = String::from_utf8(bytes).expect("a batch file is text");
        assert!(!text.trim().is_empty(), "{} is empty", script.display());
        let lone_lf = text
            .char_indices()
            .filter(|&(i, c)| c == '\n' && (i == 0 || !text[..i].ends_with('\r')))
            .count();
        assert_eq!(
            lone_lf,
            0,
            "{} has {lone_lf} LF-only line endings; cmd.exe needs CRLF",
            script.display()
        );
    }
}

#[test]
fn every_shell_script_the_linux_build_runs_parses() {
    // `bash -n` reads and parses without executing. Every platform this
    // suite runs on has a bash: the Linux and macOS runners natively, the
    // Windows ones through Git or WSL.
    //
    // The script arrives on stdin rather than as a file name, and that is
    // not a stylistic choice. On a Windows host `bash` on PATH is as likely
    // to be `System32\bash.exe`, the WSL launcher, as Git's, and the WSL one
    // cannot open a path from this side at all: `C:\...` reaches it with the
    // separators eaten as escapes, and `C:/...` names a directory that does
    // not exist inside the distribution. Either way the parse that was
    // supposed to be the test never happened, and it failed as a missing
    // file rather than as a syntax error. Handing over the text works on
    // every bash, and the file name appears in the assertion below rather
    // than in bash's message, which is where it was useful anyway.
    let scripts = linux_guest_scripts();
    assert!(scripts.len() >= 3, "only {} scripts found", scripts.len());

    let Some(bash) = RealRunner.which("bash") else {
        println!("skipping: no bash on PATH to parse the guest scripts with");
        return;
    };
    let parse = |text: String| {
        RealRunner
            .capture(
                &crate::runner::Cmd::new(bash.to_string_lossy())
                    .arg("-n")
                    .stdin(text),
            )
            .expect("bash runs")
    };

    // A negative control, because everything below now rests on bash
    // reading its stdin: a pipe that delivered nothing would make every
    // script in the repository parse perfectly.
    assert!(
        !parse("echo 'unterminated\n".to_owned()).success(),
        "bash accepted an unterminated quote, so it is not reading what it is given"
    );
    // And a control for the failure bash only warns about: a heredoc whose
    // terminator never matches parses with exit 0 and a warning on stderr,
    // so an exit-code check alone would wave through a script the heredoc
    // has swallowed whole. The warning check below is what catches it.
    //
    // Apple ships bash 3.2, which exits 0 and says nothing at all about
    // one. There the loops below check the exit code and no more, which is
    // worth printing rather than leaving as a check that catches nothing.
    let swallowed = parse("cat <<'EOF'\nhello\nEOFX\n".to_owned());
    assert!(
        swallowed.success(),
        "bash -n changed how it reports an unterminated heredoc \
         (exit {:?}, stderr {:?})",
        swallowed.code,
        swallowed.stderr.trim()
    );
    if !swallowed.stderr.contains("warning:") {
        println!(
            "this bash does not warn about an unterminated heredoc, \
             so the scripts below are checked by exit code alone"
        );
    }

    let mut texts: Vec<(String, String)> = scripts
        .into_iter()
        .map(|script| {
            let text = std::fs::read_to_string(&script)
                .unwrap_or_else(|e| panic!("cannot read {}: {e}", script.display()));
            (script.display().to_string(), text)
        })
        .collect();
    // The shell the orchestrator sends over SSH belongs here too: it is
    // built by string formatting, which is the mistake this parser is for,
    // and nothing else reads it before a guest does.
    texts.push((
        "vm: place the screens".to_owned(),
        crate::session::screens::place_screens_command(),
    ));
    texts.push((
        "vm: map the pointer".to_owned(),
        crate::session::screens::map_pointer_command(),
    ));

    for (name, text) in texts {
        let out = parse(text);
        assert!(
            out.success() && !out.stderr.contains("warning:"),
            "{name} does not parse cleanly: {}",
            out.stderr.trim()
        );
    }

    // And the generated ones, which get the check for the same reason: the
    // hand-over's install script is three heredocs built by formatting, and
    // a syntax error in it reaches nobody but the guest.
    let generated = generated_linux_scripts();
    assert!(generated.len() >= 3, "only {} generated", generated.len());
    for (name, text) in generated {
        let out = parse(text);
        assert!(
            out.success() && !out.stderr.contains("warning:"),
            "{name} does not parse cleanly: {}",
            out.stderr.trim()
        );
    }
}

#[cfg(windows)]
#[test]
fn every_generated_powershell_script_parses() {
    let scripts = all_scripts();
    assert!(
        scripts.len() >= 10,
        "only {} scripts checked",
        scripts.len()
    );

    let out = check(&scripts);
    assert!(
        out.success(),
        "the checker itself failed: {:?} {}",
        out.code,
        out.stderr
    );

    let failures: Vec<&str> = out
        .stdout
        .lines()
        .filter(|line| line.starts_with("FAIL "))
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));

    let checked = out.stdout.lines().filter(|l| l.starts_with("OK ")).count();
    assert_eq!(
        checked,
        scripts.len(),
        "not every script was reported on:\n{}",
        out.stdout
    );
}

#[cfg(windows)]
#[test]
fn the_checker_would_notice_a_broken_script() {
    // Without this, a checker that silently reported nothing would look
    // exactly like a clean run.
    let broken = vec![(
        "deliberately broken".to_owned(),
        "if ($x { Write-Output 'unclosed'".to_owned(),
    )];
    let out = check(&broken);
    assert!(
        out.stdout.contains("FAIL deliberately broken"),
        "{}",
        out.stdout
    );
}
