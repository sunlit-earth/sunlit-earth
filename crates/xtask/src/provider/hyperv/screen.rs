//! The size of the guest's console, and what to say about the window it opens in.

use crate::provider::console;
use crate::provider::target::Target;
use crate::runner::ps_quote;

/// The modes the automatic choice picks from, smallest first.
///
/// Every one of them is in the list the guest's synthetic adapter advertises
/// (`CIM_VideoControllerResolution`, read inside a running guest on
/// 2026-08-21), and the largest is where that list ends. `Set-VMVideo` accepts
/// more than that and the guest honours it: 2560x1440 was set and the guest
/// came up in it. Going past what the adapter offers is a thing to ask for
/// rather than to be given, so it is reachable through [`RESOLUTION_ENV`] and
/// not from here.
pub const CONSOLE_MODES: [(u32, u32); 6] = [
    (1024, 768),
    (1280, 800),
    (1440, 900),
    (1600, 900),
    (1680, 1050),
    (1920, 1080),
];

/// Room to leave between the guest's framebuffer and the edges of the host's
/// screen: the window's borders across, and its title bar plus `vmconnect`'s
/// own toolbar and status bar down. A guest larger than the screen it is shown
/// on is the same problem as one too small, arrived at from the other side.
///
/// The work area this is subtracted from already excludes the host's taskbar.
const WINDOW_MARGIN: (u32, u32) = (32, 120);

/// The resolution to give a guest's console, and why.
///
/// A Hyper-V guest is seen through a basic `vmconnect` session, which shows the
/// framebuffer as it is: the window is the resolution, and there is no dragging
/// it larger. That makes the resolution the only lever, and 1024x768, which is
/// what a guest picks when nothing tells it otherwise, is a small window on any
/// screen bought in the last decade.
///
/// So the largest mode that fits the host's own screen, which is what makes it
/// right on a laptop and on a 3440x1440 desktop without either being
/// configured. An explicit request wins outright, including one larger than
/// anything here. A host whose screen size could not be read keeps today's
/// behaviour rather than guessing a size that might not fit, and the caller
/// says which of the three happened.
pub fn console_resolution(
    requested: Option<(u32, u32)>,
    host_work_area: Option<(u32, u32)>,
) -> (u32, u32) {
    if let Some(size) = requested {
        return size;
    }
    let smallest = CONSOLE_MODES[0];
    let Some((area_width, area_height)) = host_work_area else {
        return smallest;
    };
    let (margin_width, margin_height) = WINDOW_MARGIN;
    let width_budget = area_width.saturating_sub(margin_width);
    let height_budget = area_height.saturating_sub(margin_height);
    CONSOLE_MODES
        .into_iter()
        .rfind(|&(width, height)| width <= width_budget && height <= height_budget)
        .unwrap_or(smallest)
}

/// The marker the work-area query prints, and the script that prints it.
///
/// `Screen.PrimaryScreen.WorkingArea` rather than the whole virtual desktop or
/// the monitor's raw mode: it is the one that already excludes the taskbar, and
/// on a multi-monitor host the console window opens on one screen rather than
/// across all of them.
pub const WORK_AREA_MARK: &str = "WORKAREA=";

pub fn work_area_script() -> String {
    format!(
        "Add-Type -AssemblyName System.Windows.Forms\n\
         $screen = [System.Windows.Forms.Screen]::PrimaryScreen\n\
         if ($screen) {{\n  \
         $area = $screen.WorkingArea\n  \
         Write-Output ('{WORK_AREA_MARK}{{0}}x{{1}}' -f $area.Width, $area.Height)\n\
         }}\n"
    )
}

/// The work area out of that script's output, if it printed one.
pub fn parse_work_area(stdout: &str) -> Option<(u32, u32)> {
    stdout
        .lines()
        .find_map(|line| line.trim().strip_prefix(WORK_AREA_MARK))
        .and_then(console::parse_resolution)
}

/// What to say when a console asks for credentials it was not supposed to ask
/// for.
///
/// Every text that tells somebody a guest offers no enhanced session can be
/// wrong in this one way, so the sentence lives once and all of them print it:
/// [`view_note`] below, and the closing text of `vm smoke --keep` and of a
/// `vm up` or `e2e --keep` whose hand-over failed.
///
/// Hedged deliberately. Remote Desktop Services running in a guest nobody handed
/// over has more than one cause: a golden image built before the one that
/// disables the service, which is the usual one and the reason this text exists
/// at all; a hand-over that started the service and then failed before
/// the guest confirmed it, which leaves the service running and the record
/// saying otherwise; and a guest that is still being installed, which has no
/// golden image behind it at all and whose reader is already running the command
/// that fixes the first case. Naming one of them as the cause misdiagnoses the
/// other two, so the explanation names all three and the advice, which does not
/// depend on which it is, comes first.
///
/// What the dialog wants is not discussed, on purpose. It differs by cause, and
/// telling somebody how to satisfy a dialog they have just been told to cancel
/// is an invitation to try.
pub const CREDENTIAL_DIALOG_CAVEAT: &str = "If a credential dialog appears anyway, cancel it rather than signing in: \
     connecting takes the console session over, and nothing in this guest was \
     prepared for anybody to connect to it. What the dialog means is that Remote \
     Desktop Services is running in there, and that has more than one cause. \
     Usually it is a golden image built before the one that disables the service, \
     which `cargo xtask vm build-image windows` replaces. A hand-over that \
     started the service and then failed before the guest confirmed it looks the \
     same from here, and so does a guest that is still being installed, which has \
     no golden image behind it yet.";

/// What to say about the session `vmconnect` is about to open, which depends on
/// whether this guest was handed over.
///
/// A guest handed over to a person has been given a passwordless account and a
/// running Remote Desktop service, so the enhanced session vmconnect prefers is
/// there for the taking, and it is the only session that can be resized. Any
/// other guest has neither, so vmconnect opens the basic session that is safe to
/// watch and asks for nothing. The two cases have opposite advice, and printing
/// both would leave the reader to work out which applies.
///
/// Keyed on the hand-over rather than on the reason the guest was started for,
/// because the reason is decided before the boot and the hand-over is a thing
/// the guest confirmed afterwards. The advice below is about what a dialog will
/// ask for, and a hand-over that did not happen leaves no dialog to answer;
/// [`CREDENTIAL_DIALOG_CAVEAT`] is what covers the guests where that is wrong.
///
/// The target is asked about because this hypervisor can hold either guest:
/// `SUNLIT_EARTH_VM_PROVIDER=hyperv` moves the Linux one onto it, and every
/// sentence below about accounts, passwords and Remote Desktop Services is about
/// the Windows guest's hand-over, which is not implemented for the other one.
pub fn view_note(target: Target, handed_over: bool) -> String {
    if target != Target::Windows {
        // A guest on this hypervisor that no hand-over touches, which is what
        // the override produces. It has an enhanced session's dialog to answer
        // for nobody and no blank password to promise, so it is described as the
        // console it opens rather than as a Windows guest that failed at
        // something.
        return format!(
            "This is a {target} guest on Hyper-V, which is what \
             SUNLIT_EARTH_VM_PROVIDER=hyperv produces. Nothing prepared it for \
             anybody to sign in to, so what opens is the basic console session, \
             fixed at the console resolution and carrying no clipboard: text and \
             files go in over `vm ssh` and scp. The account keeps whatever \
             password the image gave it."
        );
    }
    if handed_over {
        "It will offer an enhanced session, which is the one that can be \
         resized: the guest's desktop follows the window. The dialog wants the \
         guest's account, `tester`, and no password at all, so leave that field \
         empty and connect. A basic session needs nothing typed but is fixed at \
         the console resolution.\n\
         Enhanced is RDP, and RDP takes the console session over. That is \
         harmless here, because nothing of ours is running in this guest."
            .to_owned()
    } else {
        // The second paragraph is not hypothetical: the image ships with Remote
        // Desktop Services disabled, but staleness only warns at boot, so a
        // guest built before that change still offers the enhanced session this
        // text says it does not.
        format!(
            "This guest was not handed over, so it offers no enhanced session and \
             asks for nothing: what opens is a basic session showing the console \
             desktop as it is. That is deliberate for a guest with a run in it. An \
             enhanced session is RDP, and connecting would take the console session \
             out from under the job, which is where its windows are.\n\
             {CREDENTIAL_DIALOG_CAVEAT}\n\
             Watching is harmless; clicking during a run perturbs it."
        )
    }
}

/// The line that fixes the guest's console resolution.
///
/// Here rather than anywhere later because the cmdlet refuses to run against a
/// VM that is on: "the virtual machine must be turned off to set the resolution
/// type or the horizontal or vertical resolution". Between `New-VM` and
/// `Start-VM` is the only window either create script has, and it is enough:
/// the mode is in place before the firmware draws anything, so the console is
/// the right size from the first frame rather than after a logon.
///
/// `Single` and not `Maximum`: `Maximum` advertises a list up to the size given
/// and leaves the guest to pick, which it does exactly as it does today, at
/// 1024x768. `Single` advertises one mode, so the guest has nothing else to
/// choose. What that costs is changing the resolution from inside the guest,
/// which is a trade worth making: the resolution now comes from the host, where
/// the screen it has to fit on is.
pub fn video_script(name: &str, (width, height): (u32, u32)) -> String {
    format!(
        "Set-VMVideo -VMName {name} -ResolutionType Single \
         -HorizontalResolution {width} -VerticalResolution {height}\n",
        name = ps_quote(name),
    )
}

#[cfg(test)]
mod tests;
