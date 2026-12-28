//! The saved connection settings that answer `vmconnect`'s dialog.

use std::path::{Path, PathBuf};

/// The host `vmconnect` is pointed at, in both places that name one.
///
/// It is the argument `vmconnect` is started with and the `VmServerName` in the
/// settings it reads, from here so that the two agree. They did not to begin
/// with: the file said `%COMPUTERNAME%`, which is what the dialog's own checkbox
/// writes, while the process was started against `localhost`. The dialog was
/// suppressed anyway, so `vmconnect` keys the settings on the file name, but a
/// version that ever compared or used the name in the file would have connected
/// somewhere the caller never asked for. Both spellings reach this same machine,
/// and this one is the connection actually being made.
pub const VMCONNECT_SERVER: &str = "localhost";

/// The directory `vmconnect` keeps its per-VM settings in.
///
/// In the roaming profile beside `vmconnect.config`. Found by watching what the
/// connection dialog's "save my settings for future connections to this virtual
/// machine" checkbox wrote.
pub fn vmconnect_settings_dir(app_data: &Path) -> PathBuf {
    app_data
        .join("Microsoft")
        .join("Windows")
        .join("Hyper-V")
        .join("Client")
        .join("1.0")
}

/// The prefix and suffix of one of those settings files.
const SETTINGS_PREFIX: &str = "vmconnect.rdp.";

const SETTINGS_SUFFIX: &str = ".config";

/// Where `vmconnect` keeps its settings for one VM.
///
/// A .NET settings document per VM identifier. The name is upper case as the
/// checkbox writes it, and the identifier in it is the VM's own, so a guest
/// recreated under the same name gets a new one and is asked again.
pub fn vmconnect_settings_path(app_data: &Path, vm_id: &str) -> PathBuf {
    vmconnect_settings_dir(app_data).join(format!(
        "{SETTINGS_PREFIX}{}{SETTINGS_SUFFIX}",
        vm_id.to_uppercase()
    ))
}

/// Whether a file name in that directory is a per-VM settings document at all.
///
/// The name filter comes first because it decides what is worth opening:
/// everything else in there belongs to the user rather than to us.
pub fn looks_like_settings(file_name: &str) -> bool {
    file_name.starts_with(SETTINGS_PREFIX) && file_name.ends_with(SETTINGS_SUFFIX)
}

/// Whether one such file is a settings document of ours, naming this VM.
///
/// Both halves are needed and neither is enough. The name says it is a per-VM
/// settings document rather than `vmconnect.config` or anything else somebody
/// keeps in their roaming profile; the VM name inside says the document is one
/// of ours, since the identifier in the file name is a number nothing on the
/// host can be matched against once the VM is gone.
pub fn is_our_settings(file_name: &str, text: &str, vm_name: &str) -> bool {
    looks_like_settings(file_name) && text.contains(&format!("<value>{vm_name}</value>"))
}

/// Delete the settings files that name this VM, except one to keep.
///
/// One file per boot, two kilobytes each, in a directory that is the user's
/// rather than ours: small, but litter of a kind nothing else would ever clean
/// up, since the VM it was named after no longer exists. Called from two places
/// for the two ways one becomes stale: before a console opens, where the file
/// about to be used is the one to keep, and when the VM is destroyed, where
/// there is nothing left to keep it for.
///
/// Best effort throughout. A file that cannot be read is not one to delete, and
/// a directory that cannot be listed holds nothing this is willing to guess at.
pub fn forget_settings(app_data: &Path, vm_name: &str, keep: Option<&Path>) {
    let dir = vmconnect_settings_dir(app_data);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    // Kept by name rather than by comparing paths: everything here is in the
    // one directory, and the file system these names came off is
    // case-insensitive while `PathBuf` is not. A write to a name that differs
    // only in case lands in the existing file, which would then not match the
    // path that wrote it and would be swept as an earlier guest's.
    let keep = keep
        .and_then(Path::file_name)
        .and_then(|name| name.to_str());
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !looks_like_settings(name) || keep.is_some_and(|keep| keep.eq_ignore_ascii_case(name)) {
            continue;
        }
        // The file says which VM it belongs to, and that is the only thing that
        // makes it ours to delete.
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if is_our_settings(name, &text, vm_name) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Those settings, with the dialog already answered.
///
/// `SavedConfigExists` and `SaveButtonChecked` are the two that matter: with
/// them the dialog does not open, and `vmconnect` goes straight to the session.
/// Everything else is what the checkbox itself saves, kept as it writes it,
/// except the desktop size, which is the same size the basic session's console
/// gets. It is only the starting size in an enhanced session, since dragging the
/// window changes it, and starting at the size that fits this screen is better
/// than starting at whatever was last on the dialog's slider.
///
/// A whole file rather than an edit: it is written before every connection, for
/// an identifier that did not exist until this guest booted, so there is never
/// an existing one of ours to preserve.
pub fn vmconnect_settings(vm_name: &str, (width, height): (u32, u32)) -> String {
    let setting = |name: &str, kind: &str, value: &str| {
        format!(
            "        <setting name=\"{name}\" type=\"{kind}\">\n            \
             <value>{value}</value>\n        </setting>\n"
        )
    };
    let bool_setting = |name: &str, value: bool| {
        setting(name, "System.Boolean", if value { "True" } else { "False" })
    };
    let string_setting = |name: &str, value: &str| setting(name, "System.String", value);
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <configuration>\n    \
         <Microsoft.Virtualization.Client.RdpOptions>\n\
         {saved}{save_button}{size}{name}{host}\
         {clipboard}{printer}{enable_printer}{smartcards}{webauthn}\
         {audio_capture}{audio_playback}{full_screen}{all_monitors}\
         {drives}{usb}{pnp}    \
         </Microsoft.Virtualization.Client.RdpOptions>\n\
         </configuration>",
        saved = bool_setting("SavedConfigExists", true),
        save_button = bool_setting("SaveButtonChecked", true),
        size = setting(
            "DesktopSize",
            "System.Drawing.Size",
            &format!("{width}, {height}")
        ),
        name = string_setting("VmName", vm_name),
        host = string_setting("VmServerName", VMCONNECT_SERVER),
        clipboard = bool_setting("ClipboardRedirection", true),
        printer = bool_setting("PrinterRedirection", true),
        enable_printer = bool_setting("EnablePrinterRedirection", true),
        smartcards = bool_setting("SmartCardsRedirection", true),
        webauthn = bool_setting("WebAuthnRedirection", true),
        audio_capture = bool_setting("AudioCaptureRedirectionMode", false),
        audio_playback = setting(
            "AudioPlaybackRedirectionMode",
            "Microsoft.Virtualization.Client.RdpOptions+AudioPlaybackRedirectionType",
            "AUDIO_MODE_REDIRECT"
        ),
        full_screen = bool_setting("FullScreen", false),
        all_monitors = bool_setting("UseAllMonitors", false),
        // Empty, as the dialog leaves them: nothing of the host's is shared
        // with a guest that exists to be thrown away.
        drives = string_setting("RedirectedDrives", ""),
        usb = string_setting("RedirectedUsbDevices", ""),
        pnp = string_setting("RedirectedPnpDevices", ""),
    )
}

#[cfg(test)]
mod tests;
