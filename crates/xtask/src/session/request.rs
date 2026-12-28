//! What a boot may be asked for: the desktop, the session type and the screens,
//! each checked against the image.

use crate::provider::desktop::{Desktop, Login, SessionType};
use crate::provider::target::Image;

/// Which desktop a guest may be asked to boot into, and whether it may be
/// asked at all.
///
/// Only the Debian 13 image carries more than one, so the flag is refused for
/// every other image rather than ignored: a run whose `--desktop` did nothing is
/// a run whose results are about a desktop nobody chose. The Linux builder is
/// the sharper case, because it has no session at all to choose one for.
pub fn desktop_for(image: Image, requested: Option<Desktop>) -> Result<Option<Desktop>, String> {
    match (image, requested) {
        (Image::Linux, chosen) => Ok(chosen),
        (_, None) => Ok(None),
        (_, Some(desktop)) if image.has_desktop() => Err(format!(
            "--desktop {desktop} is a Debian 13 guest option; the {image} image has \
             one desktop and no way to choose another"
        )),
        (_, Some(desktop)) => Err(format!(
            "--desktop {desktop} asks for a session the {image} image does not have: \
             it carries no desktop at all, which is what keeps it small and what \
             keeps a compiler out of the images the suite runs in"
        )),
    }
}

/// Which session a guest may be asked to log into, and whether it may be asked
/// at all.
///
/// A session type with no desktop is the image default's desktop, KDE, on that
/// type, and a desktop with no session type gets the one it runs on: X11 where
/// it has it, Wayland for sway. The refusals off the Linux image mirror [`desktop_for`]'s, for the
/// same reason.
pub fn login_for(
    image: Image,
    desktop: Option<Desktop>,
    session_type: Option<SessionType>,
) -> Result<Option<Login>, String> {
    let desktop = desktop_for(image, desktop)?;
    match (image, session_type) {
        (Image::Linux, None) => desktop
            .map(|d| Login::new(d, d.default_session_type()))
            .transpose(),
        (Image::Linux, Some(session_type)) => Login::new(
            desktop.unwrap_or(Login::IMAGE_DEFAULT.desktop()),
            session_type,
        )
        .map(Some),
        (_, None) => Ok(None),
        (_, Some(session_type)) if image.has_desktop() => Err(format!(
            "--session-type {session_type} is a Debian 13 guest option; the {image} \
             image has one session and no way to choose another"
        )),
        (_, Some(session_type)) => Err(format!(
            "--session-type {session_type} asks for a session the {image} image does \
             not have: it carries no desktop at all"
        )),
    }
}

/// What a boot is asked for beyond the image itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BootRequest {
    pub desktop: Option<Desktop>,
    pub session_type: Option<SessionType>,
    pub screens: u16,
}

impl BootRequest {
    /// The image as it was built: its own default session on one screen.
    pub const PLAIN: Self = Self {
        desktop: None,
        session_type: None,
        screens: 1,
    };

    /// The request checked against the image: the session to name, if any, and
    /// how many screens.
    ///
    /// More than one screen is refused under Wayland because both halves of
    /// placing them are X11 commands: `xrandr` moves the outputs and `xinput`
    /// maps the pointer, and neither reaches a Wayland compositor's outputs.
    pub fn check(self, image: Image) -> Result<(Option<Login>, u16), String> {
        let login = login_for(image, self.desktop, self.session_type)?;
        let screens = screens_for(image, self.screens)?;
        if screens > 1
            && let Some(login) = login.filter(|l| l.session_type() == SessionType::Wayland)
        {
            let label = login.label();
            let instead = if login.desktop().session(SessionType::X11).is_some() {
                format!(
                    "--session-type x11 gives {screens} screens, and a Wayland session \
                     runs on one"
                )
            } else {
                format!("{label} has no X11 session, so it runs on one screen")
            };
            return Err(format!(
                "--screens {screens} with {label} asks for a layout nothing here can \
                 make: the screens are placed with xrandr and the pointer mapped with \
                 xinput, and neither can move a Wayland compositor's outputs. {instead}"
            ));
        }
        Ok((login, screens))
    }
}

/// The most screens a guest may be asked for.
///
/// Not virtio-gpu's limit, which is sixteen scanouts: four is more than any
/// layout worth testing, and every screen past the first costs a VNC server, a
/// loopback port, and a share of a software renderer that is already the
/// slowest thing in the guest.
pub const MAX_SCREENS: u16 = 4;

/// How many screens a guest may be asked for, and whether it may be asked at
/// all.
///
/// One is never refused, because one is what every guest already has and a flag
/// that changes nothing is not worth a refusal. More than one is the Debian 13
/// guest's alone. The Windows guest cannot have it: its adapter has a single
/// head under either hypervisor, `Set-VMVideo` has no monitor count, and
/// `Hyper-V`'s multi-monitor path is an enhanced session that takes its monitors
/// from the host's own, so a second screen there is a display driver inside the
/// guest rather than a flag out here. The builders have no session to put a
/// second screen in front of.
pub fn screens_for(image: Image, requested: u16) -> Result<u16, String> {
    if requested == 0 {
        return Err("--screens 0 asks for a guest with no console at all; the \
                    fewest screens a guest can have is 1"
            .to_owned());
    }
    if requested == 1 {
        return Ok(1);
    }
    match image {
        Image::Linux if requested <= MAX_SCREENS => Ok(requested),
        Image::Linux => Err(format!(
            "--screens {requested} is more than the {MAX_SCREENS} a guest may be \
             asked for; every screen past the first is another VNC server and \
             another share of a software renderer"
        )),
        Image::Windows | Image::WindowsBuilder => Err(format!(
            "--screens {requested} asks the {image} image for something its video \
             adapter does not have: one head, whichever hypervisor is holding it. \
             A second screen in a Windows guest is an indirect display driver \
             installed inside it, not a flag out here"
        )),
        Image::LinuxBuilder => Err(format!(
            "--screens {requested} asks for screens the {image} image has no \
             session to put in front of: it carries no desktop at all, which is \
             what keeps it small"
        )),
    }
}

#[cfg(test)]
mod tests;
