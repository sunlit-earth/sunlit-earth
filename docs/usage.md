# Command line and display reference

The [README](../README.md#using-the-app) covers everyday use. This reference contains additional launch options, display diagnostics, the camera fixed toward the Sun, and file locations.

## Installing on Windows

`sunlit-earth-<version>-windows-x86_64-setup.exe` on the [releases page](https://github.com/sunlit-earth/sunlit-earth/releases) installs Sunlit Earth for your user account and needs no administrator rights. Its first page has two choices, a Start menu entry, which is on by default, and a desktop icon, which is off, and its last page offers to launch the app. The app goes to `%LOCALAPPDATA%\Programs\Sunlit Earth`, and is listed under Settings > Apps > Installed apps. The installer is not signed, so SmartScreen will probably warn about it: click "More info", then "Run anyway".

To upgrade, run the newer installer. If the installed copy is running, it asks before it closes it; a copy running from another folder, the portable release for example, keeps running. Your settings, your choices about the Start menu entry and the desktop icon, and "Start on login" stay as they are. Unticking a box in an upgrade removes the shortcut that an earlier run of the installer created. Once the files are being copied, the installer cannot be cancelled. If it cannot replace a file, because another program has it open for example, it asks whether to try again, skip the file or cancel. Files it has already replaced are not put back, so after cancelling there the program folder can hold files of both versions. It can also lack images that only the new version has, and the app then draws a plain grid instead of the Earth. Running the installer again completes the upgrade.

To uninstall, use Settings > Apps > Installed apps, or right-click the entry in the Start menu. The uninstaller first asks whether to delete the settings and data in `%LOCALAPPDATA%\SunlitEarth` too, with No as the default. It then closes every running copy of the app, after asking, removes the program and its shortcuts, and switches "Start on login" off if that entry starts the installed copy. If the app does not close, or you choose Cancel, nothing is removed. A copy from Scoop or from the portable release uses the same folder, and the picture on your desktop may be in it. A folder named `vm` in there is kept in any case: it holds the virtual machine images of people who develop Sunlit Earth. Data moved elsewhere with the environment overrides below is never deleted.

Both can run without questions, for example from a script: `/VERYSILENT /SUPPRESSMSGBOXES` after the installer's name, or after `unins000.exe` in the program folder. A silent run closes the app without asking and does not start it again, and a silent uninstall always keeps the settings and data. If the app does not close within ten seconds, the run stops with an exit code other than 0 and changes nothing. The same happens when `sunlit-earth.exe` in the program folder is read-only or open in another program. A silent upgrade that cannot replace a file stops with exit code 5, and the program folder is then in the mixed state described above.

## Installing with a package manager

Stable releases are published to a Scoop bucket and a Homebrew tap of this project's own, [sunlit-earth/scoop-bucket](https://github.com/sunlit-earth/scoop-bucket) and [sunlit-earth/homebrew-tap](https://github.com/sunlit-earth/homebrew-tap). Both are written by `package-managers.yml` when a release is published, and only after the new manifest has been installed and run on every platform it serves ([testing.md](testing.md#cicd)). Prereleases are not published there. The two repositories get their first manifests with the stable 0.2.0 release, so until then they are empty.

**Windows, with Scoop.**

```powershell
scoop bucket add sunlit-earth https://github.com/sunlit-earth/scoop-bucket
scoop install sunlit-earth/sunlit-earth
```

This gives a Sunlit Earth entry in the Start Menu and a `sunlit-earth` command in the terminal. Scoop downloads without marking the file as coming from the internet, so SmartScreen does not ask about it. `scoop update sunlit-earth` skips the app while it is running, so quit it from its tray icon first; Scoop says so after the install too.

**macOS, with Homebrew.**

```bash
brew install --cask sunlit-earth/tap/sunlit-earth
```

This puts `Sunlit Earth.app` in `/Applications` and a `sunlit-earth` command on `PATH`. The cask removes the quarantine attribute Homebrew sets on the download, so the app should open without the System Settings step described below; a hosted runner shows the attribute gone and the app starting, and whether a real Mac shows no dialog is still a tester question ([platforms.md](platforms.md)). That is a choice with a cost you should know about: the app is ad-hoc signed and not notarized, and without the attribute Gatekeeper never assesses it. Homebrew deprecated its own `--no-quarantine` flag in 5.0.0, alongside requiring casks in its official repository to pass Gatekeeper. Installing through this tap means trusting this project's release pipeline in place of that check. `brew uninstall --cask sunlit-earth` quits and removes the app, and `brew uninstall --zap --cask sunlit-earth` also deletes `~/Library/Application Support/SunlitEarth`. Leaving out `--cask` on a Mac gives `Linux is required for this software.`, because the tap's formula of the same name is the Linux one.

**Linux, with Homebrew.**

```bash
brew install sunlit-earth/tap/sunlit-earth
```

This installs the binary and its textures under Homebrew's prefix and a `sunlit-earth` command on `PATH`. A formula cannot write into your home directory, so the desktop entry and icons are one more command, which the install prints as a caveat:

```bash
$(brew --prefix)/opt/sunlit-earth/libexec/assets/linux/install-user.sh --exec $(brew --prefix)/opt/sunlit-earth/bin/sunlit-earth
```

`--exec` matters because a desktop session's launcher usually does not have Homebrew's `bin` on its `PATH`, and the `opt` path stays the same across upgrades. Before `brew uninstall sunlit-earth`, remove the entry again with `$(brew --prefix)/opt/sunlit-earth/libexec/assets/linux/install-user.sh --uninstall`. The render needs a Vulkan driver, as it does for the tarball.

## Installing on macOS

The macOS build has never been run on a Mac. Nobody working on this project owns Apple hardware, so it is written against Apple's documentation, compiled and unit-tested on a hosted macOS runner, and that is the whole of the evidence behind it. [macos-testing.md](macos-testing.md) says what a tester with a Mac could report back.

Two archives are published for each Mac architecture, `<arch>` being `aarch64` for Apple Silicon and `x86_64` for Intel: `sunlit-earth-<version>-macos-<arch>-app.zip` holds `Sunlit Earth.app`, and `sunlit-earth-<version>-macos-<arch>-terminal.tar.gz` holds the same binary with its textures and no bundle. Both are signed ad-hoc, because notarization needs an Apple Developer Program membership this project does not have, and Gatekeeper treats an ad-hoc signed download as unverified. Since macOS 15.1 there is no Control-click "Open" shortcut around that.

**The app bundle.** Unzip the archive, which gives a folder holding `Sunlit Earth.app` and a `README.txt`, and move the app to Applications. Double-clicking it the first time gives a dialog saying macOS could not verify that the app is free of malware. Open System Settings, go to Privacy & Security, scroll to the bottom, and choose Open Anyway for Sunlit Earth; on macOS 26 that step asks for an administrator password. `xattr -dr com.apple.quarantine "/Applications/Sunlit Earth.app"` does the same thing in one line, by removing the quarantine attribute the browser set.

**The plain binary.** Downloading the tarball with `curl` and unpacking it with `tar` in Terminal avoids Gatekeeper entirely, because quarantine is an extended attribute that browsers and Archive Utility set and `tar` does not:

```bash
curl -L -O https://github.com/sunlit-earth/sunlit-earth/releases/latest/download/sunlit-earth-0.1.0-macos-aarch64-terminal.tar.gz
tar xzf sunlit-earth-0.1.0-macos-aarch64-terminal.tar.gz
cd sunlit-earth-0.1.0-macos-aarch64-terminal
./sunlit-earth
```

Started this way the app prints its log to the terminal it came from, which is the shape a bug report wants. Downloading that same tarball in Safari and unpacking it by double-clicking does not avoid Gatekeeper: Archive Utility propagates the quarantine attribute to what it extracts.

To render an image from the bundle, the executable is at `"/Applications/Sunlit Earth.app/Contents/MacOS/sunlit-earth"`.

## Launch options

The main options are:

- `--mode <tray|window>` selects tray or window mode.
- `--tray-start <visible|hidden>` controls the initial main window visibility in tray mode.
- `--quality <low|medium|high>` overrides the saved quality tier for one run.
- `--texture-resolution <8192|4096|2048>` overrides the texture width for one run.
- `--software-rendering` requests a software adapter.
- `--textures-dir PATH` selects a texture directory.
- `--log-level LEVEL` controls logging within the levels compiled into the binary.
- `--ipc-socket NAME` enables the optional local control socket used by the desktop tests.

Run `sunlit-earth --help` for the full list. Use `sunlit-earth.exe` on Windows or `./sunlit-earth` from the extracted folder on Linux. From a source checkout, prefix app arguments with `cargo app --`.

```bash
cargo app -- render --output earth.png --width 1920 --height 1080
cargo app -- displays
cargo app -- displays --out ./plan
```

`render` produces a single PNG without a window. `displays` prints the detected monitors, anchor, and wallpaper plan without creating a GPU device or changing the desktop. Adding `--out` renders the planned images into the chosen directory for inspection but does not apply them as wallpaper. The text output is useful in display bug reports.

## The menu bar and the tray menu

The main window has three menus. On Windows they are in the window's own menu bar, on Linux the app draws them at the top of the window, and on macOS they are in the menu bar at the top of the screen, after the App menu every Mac app has.

- **File**: Export Image… (Ctrl+E) saves the view as a picture file (Exporting an image, below). Set as Wallpaper, Revert to Saved and Load Defaults do what the panel's three buttons do. Close Window does what the window's close button does: with a tray icon the app keeps running, without one it quits. Quit (Ctrl+Q) ends the app and remembers where the window was and how large. On macOS it is the App menu's Quit Sunlit Earth (⌘Q) instead.
- **View**: Reset Camera puts north up and the look and the frame back to their defaults, as the N and the two ↺ on the camera panel do, and keeps the position and the zoom. On Windows and Linux, Controls, Frame Guides and Pin Time Bar are checks that do what H, F and the time bar's pin do, and each carries its mark while it is on. On macOS the same three are Toggle Controls, Toggle Frame Guides and Toggle Time Bar Pin, which do the same and carry no mark. On Windows and Linux, Enter Full Screen (F11) is the last entry. On macOS the app adds no entry of its own and relies on the Enter Full Screen that macOS adds to View by itself, which has yet to be seen on a Mac; ⌃⌘F and the green title bar button work either way.
- **Help**: Mouse and Keyboard (F1) opens and closes the sheet of every gesture and key; F1 works anywhere in the window, a text field included. Website and Report an Issue… open the browser. Open Data Folder opens the folder that holds `config.toml`, the caches and the generated wallpapers (see App data below) in the file manager. Check for Updates… opens the update window and checks at once (Checking for updates, below). About Sunlit Earth opens the About window; on macOS it is in the App menu instead.

On macOS the App menu is the one the toolkit makes for every app, with the app's own About Sunlit Earth and Quit Sunlit Earth in it. Its Hide (⌘H) hides the window without the tray menu noticing, so the tray's first entry still says Hide afterwards: choosing it once puts things right, and choosing it again shows the window.

The tray menu has Show or Hide, whichever the window needs next, then Refresh Now, Auto-refresh and Start on login, then Check for Updates…, Website, About and Quit. On Windows and Linux a click on the tray icon also shows or hides the window; on macOS a click opens the menu.

## Checking for updates

Once a day Sunlit Earth asks `https://sunlit.earth/releases/v1.json` whether a newer release exists. The first check runs 30 seconds after the app starts, unless the last one was less than a day ago; after that it runs every 24 hours for as long as the app runs, and a computer that slept through the day checks soon after it wakes. A check that fails says nothing and tries again an hour later. Nothing is downloaded or installed: the app tells you, and you update the way you installed it.

While a newer version is on offer, the tray's entry reads "Update Available: 0.7.0…" instead of "Check for Updates…", and a banner at the foot of the panel says "Version 0.7.0 is available" with a Details button and a close button. Details opens the update window. Once the update window has been opened or the banner closed, the banner stays away for that version, across restarts too, and comes back for the next one.

The update window lists every release since the one you run, newest first, with what changed in each, and a Release Notes link to the changelog on GitHub. Each release's version number links to that release's page on GitHub. Below that it says how to update:

- Installed with Scoop: quit Sunlit Earth, then run `scoop update sunlit-earth`, which the window shows in a field with a Copy button. If Scoop still reports the old version as current, run `scoop update` first.
- Installed with Homebrew: the same with `brew upgrade sunlit-earth` on Linux or `brew upgrade --cask sunlit-earth` on macOS, and `brew update` first if Homebrew reports the old version as current.
- Installed with the Windows installer: a Download button opens the new installer in the browser. Run it, and it closes Sunlit Earth and replaces the old version. While a release has no installer listed, the button opens the website's download section instead.
- Unpacked from an archive: a Download button opens the archive for your system in the browser, and below it the window says what to do with it. Where there is no archive for your system, the button opens the website's download section instead.

The tray's entry keeps naming the version until you update. Check for Updates… always checks at once, whatever the schedule and the setting say, and shows a failure with its reason.

To stop the daily check, set `update_check_enabled = false` in `config.toml`; there is no switch in the window yet. Check for Updates… still works, and what an earlier check found is still shown. A check is one request for one static file, with the user agent `sunlit.earth/<version> (<os>; <arch>)`: no identifier, no cookie, nothing about your installation.

## Auto-refresh while another application is full screen

Changing the wallpaper makes the desktop repaint every screen, which a game or a video in full screen can show as a stutter. So while another application covers a whole screen, the auto-refresh waits: when a refresh falls due, Sunlit Earth first asks whether any window of another application fills a monitor or is in full screen, and if one is, it asks again every 10 seconds and makes the wallpaper once nothing is. The next refresh is then a whole interval after that one. One covered screen holds the refresh for all of them, since the desktop repaints them together.

What waits: the auto-refresh, the one made when the app starts included, the new wallpaper after the screens change, and the redraw once sharper surface tiles arrive. What does not: Set as Wallpaper, Refresh Now and the IPC `set-wallpaper` command, which always run at once, and a refresh held at the moment you quit, which is not made on the way out. Switching the auto-refresh off while a refresh waits drops that refresh; a new wallpaper waiting for the screens or the tiles still comes once nothing covers the desktop.

On Linux the answer depends on the session; [platforms.md](platforms.md) under "Another application in full screen" lists them. Under GNOME on Wayland the app cannot see other applications' windows, and an application that keeps the screen from sleeping stands in for one in full screen there, so a video playing in a window holds the refresh too. Where the app cannot tell at all, it refreshes as before. `sunlit-earth displays` prints what it sees right now on its `fullscreen:` line, and the log names what held a refresh and for how long.

While another application pauses the auto-refresh, "Auto-refresh wallpaper" in the main window carries a "Paused" badge, and its hover text names the application. The window looks when it gets the focus and every 10 seconds while it is open. Switching to Sunlit Earth with Alt+Tab does not end the pause, since the full screen window is still open behind it; minimizing that window does.

To refresh regardless, set `auto_refresh_skip_fullscreen = false` in `config.toml`; there is no switch in the window yet.

## Exporting an image

File > Export Image… (Ctrl+E) opens a sheet over the main window that saves the view as a PNG or a JPEG. While it is open the sheet takes the window's pointer and keyboard and the scene stands still: the picture is the one the preview showed when the sheet opened, at that instant, and a running playback stays paused after the sheet closes. Close it with ×, Close, Esc or Ctrl+E again to change the view; a click beside the card does nothing. The menus stay usable, and choosing any item closes the sheet first, cancelling a running export, and then does what the item does: Frame Guides (Toggle Frame Guides on macOS) closes the sheet and toggles the guides, and File > Export Image… only closes it. Opening a menu and leaving it without a choice leaves the sheet alone. Hiding the window or quitting closes it too and cancels a running export.

The card keeps its size, and every control stays where it is, whatever happens in it: idle, exporting, done or failed, PNG or JPEG, a long message, a portrait or a wide thumbnail. Every control except the buttons has a one-line hover text.

- **Size**: plain sizes, the main display's resolution first, which is the screen the preview is framed for and the default, then common sizes, then Custom. Other monitors are not listed. Width and height can be typed in the row under the list, and Swap exchanges them. The thumbnail shows how the view is framed at that aspect, which is what a portrait or a very wide picture crops. A size past what the GPU can render or read back at once is refused with a line that names the limit.
- **Format**: PNG with a compression level from 1 (fastest, largest) to 9, or JPEG with a quality from 1 to 100. Each format keeps its own value.
- **Save to**: a path field and Browse…, which opens the system's save dialog. The field can always be typed into or pasted into, so a desktop with no file picker still exports: Linux needs an XDG desktop portal with a file chooser, or zenity, for Browse… to open anything, and when nothing opens the sheet says "No file picker opened. Type the path above." A path without `.png`, `.jpg` or `.jpeg` gets the format's extension, choosing a format rewrites the extension in the field, and typing one picks the format. While the sheet is idle and the path names an existing file, the status line under the progress bar shows a warning icon and "sunlit-earth.png exists and will be replaced." There is no confirmation step: Export replaces the file.
- **Export** is enabled once the scene has loaded what the picture needs, the clouds included when they are on. Enter exports, and during an export the button reads Cancel. The progress bar and the status line stay with the outcome ("Saved to sunlit-earth.png" or the error) until the next change in the sheet, when the replace notice comes back if it still applies. The status line is two lines high and elides a longer text.

The folder and the name are remembered across restarts, starting as `sunlit-earth` in the Pictures folder (the home folder where there is none); a remembered folder that has gone falls back the same way and keeps the name. The size, the format and the two levels are remembered after each successful export.

## Start on login

"Start on login", under "Auto-refresh wallpaper" in the main window and in the tray menu, starts Sunlit Earth hidden in the tray when you log in. It is not a setting the app stores: it writes the system's own startup entry, and reads that entry back every time it is shown, so switching it off somewhere else is what the app shows next.

- **Windows**: a `SunlitEarth` value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`. It is listed in Task Manager's Startup apps and in Settings > Apps > Startup, and switching it off there shows as off in the app, with a note saying where.
- **Linux**: `sunlit-earth.desktop` in `~/.config/autostart` (or `$XDG_CONFIG_HOME/autostart`). Plasma's and XFCE's autostart settings, Cinnamon's Startup Applications and GNOME Tweaks can all switch it off. sway, i3 and Hyprland start nothing from that folder, so the switch is disabled there and shows the line to add to the session's config instead: `exec <path to sunlit-earth> --tray-start hidden` for sway and i3, `exec-once = <path to sunlit-earth> --tray-start hidden` for Hyprland.
- **macOS**: a launch agent, `~/Library/LaunchAgents/earth.sunlit.SunlitEarth.plist`, which starts the app through `open`. Move the app to the Applications folder first: a copy opened straight from a downloaded zip runs from a temporary path that changes on every launch, and the switch refuses it. System Settings > Login Items lists the agent, under a name that is to be observed, and a switch-off there is not shown in the app.

If the entry starts a different copy of the app, for example an installed one while you run a build from source, the switch shows on and names that copy. Turning it off and on again points it at the copy you are running. The app never changes an entry on its own.

Launching the app while it already runs brings up the running app's window instead of starting a second one. If the copy you launched is another version, the window says which one is running and offers to quit it, so the next launch starts the new one.

## Several screens

The Displays group appears when the session has more than one monitor. Its modes are:

- One screen applies the view to the selected monitor and leaves the others alone where the desktop supports it.
- Mirror, the default, renders the same view for each monitor's resolution and aspect ratio.
- Extend renders one continuous scene over the desktop and divides it among the monitors.

The anchor is the monitor that receives the wallpaper in One screen mode and the monitor on which the view is centered in the other modes. Primary (automatic) follows the system's primary monitor. The layout diagram highlights the anchor. The configuration stores these choices as `display_mode` and `anchor_monitor`.

Windows, XFCE, and KDE Plasma support applying images to individual monitors. GNOME, Cinnamon, MATE, and Budgie use one wallpaper image and support spanning. LXQt uses one image for all monitors. When a desktop cannot implement the selected mode, the status line explains the fallback. See [platforms.md](platforms.md) for exact capabilities and verification status, including Wayland and mixed display scaling limitations.

## A camera fixed toward the Sun

By default the camera hangs over one place on the Earth and turns with it, so the lighting moves across the view over the day. "Fixed toward the Sun", the check at the top of Camera Position, keeps the camera where it is relative to the Sun instead: the Earth turns beneath it once a day, west to east, and a view of the day side stays a view of the day side, a sunrise at the limb stays a sunrise. Over the year the terminator still slides north and south with the seasons, at most about 0.4 degrees a day.

With the check on, the Longitude row is replaced by a Time of day row, the local solar time beneath the camera: 12:00 looks down on the noon side, 18:00 on the evening terminator, 00:00 on the middle of the night. Latitude, zoom, orientation and framing keep their meaning. Switching the check either way keeps the view where it is. A preset keeps the mode, centers its place as of the moment it is clicked, and lets it turn away from there. A left drag across the globe moves the time of day instead of the longitude. With Override date/time on, the Time slider turns the globe under a Sun that stays put, the Day slider moves the terminator north and south, and the Earth stops turning; turning the override off turns the globe to the present.

The preview is redrawn about once a pixel of the turn while it is shown, at most every 5 seconds. The wallpaper follows the auto-refresh interval, and between two refreshes the surface moves by about this many pixels on a screen 1080 pixels tall at the default 20 degree Earth field of view, twice that on a 2160 pixel one:

| Auto-refresh | Default zoom (8 radii) | Europe preset (3.2 radii) | Closest zoom (1.5 radii) |
|---|---|---|---|
| 1 minute | 2 px | 6 px | 27 px |
| 5 minutes (the default) | 10 px | 30 px | 134 px |
| 15 minutes | 29 px | 91 px | 401 px |
| 30 minutes | 57 px | 182 px | 802 px |

The configuration stores the mode as `sun_fixed` and the time of day as `solar_time`, in hours. While the mode is on, `longitude` keeps the value it had when the mode was last switched on, which is also what an older build that does not know the mode shows.

## Solar eclipses and eclipse mode

During a solar eclipse the Moon's shadow is drawn on the Earth where it falls: a soft penumbra a little more than half an Earth diameter across that darkens the ground, the clouds and the blue limb, with the umbra of a total eclipse a black spot inside it and the antumbra of an annular one a darker spot that keeps some light. It is drawn in the Blend surface mode only, from the true positions of the Sun and the Moon, so it shows at live time whenever an eclipse is under way. "Shadow on Earth" under Solar eclipse in the Celestial settings sets how dark it is drawn, and zero switches it off. Below it, "Umbra brightness" sets how much light is left where the Sun is fully covered, "Shadow reach" how far out from its darkest place the shadow stays visible, like a camera's exposure, with 100% showing the whole penumbra, and "Shadow falloff" how long it stays dark going outward.

Eclipse mode finds the eclipses for you. The button at the right end of the time bar's transport, a dark disk with a bright rim, jumps to the peak of the next solar eclipse, or of the one whose shadow is on the Earth at the time on screen, and from then on keeps the camera over the shadow as the time of day moves, whether you drag the time track, enter a time or play the clock. A panel above the bar names the eclipse and its date, lists its phases with their times, the current one highlighted (a click on one goes there), says how long totality or annularity lasts where the eclipse is greatest, or how much of the Sun a partial one covers at most, and what the time on screen shows: how soon the shadow reaches the Earth, how much of the Sun is covered at its center now, or how long ago it left. Previous and Next, the two buttons along its bottom edge, and Page Up and Page Down go to the previous and the next eclipse; Page Down with the mode off turns it on at the next one. The panel keeps its size whatever kind of eclipse it shows, so the buttons stay under the pointer while you step through them. While the mode is on the time track shows when the shadow is on the Earth that day, the penumbra faint, the umbra or the antumbra stronger, with a line at the peak and an arrow where the day cuts a band off.

The date track marks every solar eclipse of the year with the same kind of sign, a dark disk with a bright rim for a total eclipse, a bright ring for an annular one and a bright disk with a bite out of it for a partial one. Hovering a mark names the eclipse, and a click on it turns eclipse mode on there.

Zooming, looking around, moving the frame, rolling and putting north up keep the mode, and so does anything that changes the time within the eclipse's day. Taking the camera's position into your own hands ends it with the camera where it was: a drag across the globe, the orbit joystick and its arrows, the arrow keys' orbit, a preset or the Sun-fixed check. So do the button again, Now and 0, turning the date and time override off, a new date from the date track, the date picker or the Day slider, and playing or stepping the date. The mode is saved, so the wallpaper draws what the preview draws and a restart comes back to it; the configuration stores it as `eclipse_follow`.

## The controls on the preview

The camera panel in the preview's top right corner moves the camera the way the mouse does on the globe: drag around the compass ring, or drag its N around it, to roll the picture, and click the N to put north back up, push the orbit joystick inside it and hold to travel over the globe or click its arrows to step 10 degrees, use + and − or the slider beside them to zoom, and push the look and frame joysticks to aim the camera away from the Earth's center or to move the frame. A ↺ beside a joystick puts its values back. Over the ring, the N and the joysticks the pointer becomes an open hand that closes while you drag; on Windows it stays the pointing hand, since Windows draws the grabbing hand as a four-way arrow. Every control's hover text names the mouse gesture that does the same, and a gesture on the globe lights its control up. While the pointer is elsewhere the panel fades.

The foot of the panel holds four buttons in two rows: the guides button (two dashed lines crossing at a dot) and the shortcut sheet above, hide and full screen below. The guides button, or F, shows the frame guides: the outlines of a 16:9 picture and of a 4:3 one over the preview, drawn as translucent bands with each label in its own top left corner, and a cross at the center with the corners of a small 16:9 rectangle around it. In a panel too narrow for the outlines, the cross still shows that the guides are on. The preview and every render are the same picture, scaled until their short sides match, so a guide is exactly what a render of that shape shows: the preview keeps the screen as tall as the panel, shows more sky beside it in a wide panel and cuts its sides off in a narrow one, and a 16:9 render from the command line shows what lies inside the 16:9 guide. The fields of view in the settings and the two offsets are measured on that short side. The guides are off whenever the app starts, H hides them with the other controls, and they are not saved.

The full screen button, F11 (⌃⌘F on macOS) or the View menu shows the preview on the whole screen of the monitor the window is on, without the sidebar or the menu bar. The switch goes through black, and until the picture at the screen's size has rendered, the screen stays black with a note that the view is rendering and that Esc leaves. A pill at the top center reads "Exit full screen" with Esc for the first 10 seconds, then "Exit"; a click on it, Esc, the same key or the button, now with inward corners, leaves again, and the window comes back as it was. After 3 seconds without a move, a click, the wheel or a key, the controls and the pointer fade away, and any of those brings them back; the pointer over a control, a held drag, an open list or picker, and the shortcut sheet keep them up. With the time bar pinned the controls stay and only the pointer hides. The app always starts windowed.

The time bar at the bottom center shows the time on screen, in local time unless it says UTC; hovering it opens the full bar. The Time and Date tracks set the date and time the wallpaper uses, a click on the time or the date enters them exactly (a click outside the picker cancels), and Now returns to live time. Play runs the preview through time without touching the wallpaper: the Time label makes it run the clock, from real time to 6 hours a second, the Date label the date at the same time of day, from a day to 3 months a second, and the dots on either side of play pick the speed, backward on the left and forward on the right. While it plays or rests away from the setting the bar says Preview, and a click there goes back. Closing the window pauses it. The zone chip switches between local time and UTC, and the pin keeps the bar open. In a window too narrow for the whole bar it keeps its width, centered, and its two ends are cut off and fade out at the edges of the preview.

Keys act on the preview, which has the keyboard when the window opens and takes it back with a click on the globe after a sidebar control had it: the arrows or W, A, S and D orbit, with Shift they look and with Ctrl (⌘ on macOS) they move the frame; + and − zoom, Q and E roll, N puts north up; Space plays and pauses, J and L shuttle backward and forward, a step for each press or, held, a step every 0.2 seconds after the first 0.4 until K, Space, 0 or R ends the hold, K pauses, R reverses, T and G make play run the time or the date, comma and period step back and forward (with Shift by more), 0 returns to now, Page Up and Page Down go to the previous and the next solar eclipse in eclipse mode; F shows and hides the frame guides, and H the panel and the bar; F11 (⌃⌘F on macOS) enters and leaves full screen, and Esc closes the speeds, a picker, the sheet or the version notice, and leaves full screen once none of them is open. F1 or Ctrl + ? (⌘? on macOS) opens a sheet with every gesture and key, and F1 also works from a text field. Pressing Alt (Option on macOS) or AltGr stops every held key but the arrows and ends a J or L hold, and so does Ctrl pressed while Alt is down: under them many keyboard layouts let go of a key without a character the preview could see. Shift and Ctrl alone do not stop a held key; they turn the orbit into the look or the frame. The one exception is Q, which Ctrl lets go of on Windows and Linux, since Ctrl + Q quits there. Otherwise a held key stops when it is let go, even if Shift, Ctrl or the Windows key (⌘ on macOS) went down or came up while it was held, or Alt or AltGr came up, and even if that changed the character it gives, as Shift turns − into _ and, on a German keyboard, 0 into =, so a key held under Shift as = is let go as 0 once Shift is up. A key that Alt or AltGr stopped stays stopped while it is held, whatever the keyboard's auto repeat sends, until it is let go and pressed again. A few releases the preview cannot recognize: that of a key whose character changed while no modifier did, as Caps Lock does on layouts where it works as Shift Lock, or as a keyboard layout switched during the hold does (Win + Space, GNOME's Super + Space, or Ctrl + Shift or Caps Lock set as the layout toggle); that of the keypad's + pressed under AltGr and let go after Shift went down, which the Norwegian and French BÉPO layouts give no character; that of a key whose new character belongs to another key held at the same time, which ends that key's hold instead; and, with both Alt keys held and one let go, that of a key held from then on and joined by Ctrl. Such a key stops when the preview loses the keyboard, for example to a sidebar control, when it is pressed and let go again giving the character it was held with, or when another key that holds nothing is let go under other modifiers than those it went down under. The other side of this is that a held key can stop early: when a key that holds nothing is let go under modifiers other than those the held key went down under, as W held alone stops when Shift + 1 or Shift + K is typed.

## App data and environment overrides

By default, `config.toml`, the cloud cache, the tile packs the Earth is drawn from (`tile_cache/`, about 416 MiB for the year, rebuilt on first launch and when the faces change), generated wallpaper directories, memory metrics CSV files, and the update check's `update_feed.json` (the last release file it received) and `update_state.toml` (when it last checked, its `ETag`, and the version whose banner was dismissed) live under the platform's local app data directory:

- Windows uses `%LOCALAPPDATA%\SunlitEarth`.
- Linux uses `~/.local/share/SunlitEarth`.
- macOS uses `~/Library/Application Support/SunlitEarth`.

When a release changes what `config.toml` holds, its first start updates the file and keeps the one it found beside it, named after the version that file was at, such as `config.v0.toml`. Starting 0.3.0 for the first time moves a texture resolution of 4096 to 8192 and sets anti-aliasing to MSAA 2x; both are in the Rendering group.

Each wallpaper publish writes images into a fresh `gen-<id>/` directory, with one image per monitor and a canvas where required. Fresh paths let desktop shells notice updates without reading a partially rewritten image. The app manages retention and cleanup; [platforms.md](platforms.md) explains the lifecycle and the older alternating file scheme it replaced.

Started from a terminal, the app writes its log there and nowhere else. Started any other way, which is a launcher, a shortcut, or a macOS app bundle, it also writes `sunlit-earth.<date>.log` into the directory above: one file per day and a week of them kept. The newest is what to attach to a bug report, and the app's own first log line names the file it is writing.

The [environment variable reference](architecture.md#environment-knobs) covers config, textures, caches, metrics, cloud polling, and test and VM overrides. Variables that carry values generally treat blank as unset; switches documented as presence only are enabled by being present, regardless of their value.
