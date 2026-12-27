# A Windows installer that needs no administrator

## Problem

On Windows the app is a zip to unpack somewhere, or a Scoop package. Neither suits somebody who expects to download a file, run it, and find the app in the Start menu. The installer should:

- run without administrator rights,
- register the app with Windows, so it is listed under installed apps and can be uninstalled there,
- add a Start menu entry,
- offer a desktop icon,
- ask nothing else.

The zip and the Scoop package stay as they are.

Status: approved by the user on 2026-12-27, who set the requirements above and settled three points: the uninstaller offers to delete the settings and data (decision 7), the desktop icon is off by default (decision 3), and the installer ships without code signing for now (decision 10). There is no separate research document; the comparison of tools is under decision 1.

## What exists today

- `release.yml` builds the Windows binary on `windows-latest`, then `cargo xtask bundle --platform windows --verify` writes `sunlit-earth-<version>-windows-x86_64.zip` and renders from the unpacked archive. The publish job copies only `*.zip` and `*.tar.gz` into the release.
- `package-managers.yml` downloads assets by pattern, on Windows `*-windows-x86_64.zip`.
- The app finds `textures/` by walking up from its executable, so it runs from any folder that holds the bundle's layout.
- Settings and data are in `%LOCALAPPDATA%\SunlitEarth`.
- "Start on login" is the value `SunlitEarth` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, holding the quoted path of the executable. Windows records a switch-off under `Explorer\StartupApproved\Run`, with the same value name.
- In tray mode the app holds the mutex `sunlit-earth-app`.
- `session_end.rs` owns a hidden top-level window of class `SunlitEarthSessionEnd`. `WM_ENDSESSION` with a true `wParam` quits the app, by force after three seconds if the event loop does not stop.
- `install.rs` tells Scoop, Homebrew and archive copies apart from the executable's path. An archive copy is told to unpack the download and copy the files over the old ones.
- The update check reads the download from `https://sunlit.earth/releases/v1.json` by asset key, `windows-x86_64` on Windows. Without an asset for its key the button opens the website's download section.
- The binaries are not signed.

## Decisions

### 1. Inno Setup

One script covers every requirement, the license permits free use, and Inno Setup 6.7.1 is on GitHub's Windows Server 2025 runner image (seen in image 20261213.340.1). The current release is 7.1.1, with 6.7.4 as the newest of the 6 line. The script targets the runner's version 6, so the release installs no extra tool.

Considered and not chosen, mostly from general knowledge rather than from a trial of each:

- NSIS does the same job with more script of our own for the uninstall entry and for upgrades, and the runner image does not list it.
- WiX and MSI are made for managed deployment, and an install per user is the awkward case there.
- MSIX has to be signed, and its registry virtualization would probably keep the app's own `Run` value from working.
- Velopack is mainly an updater. It installs in one click, with no natural place for the desktop icon question, and it would replace the update design the app already has.

### 2. Per user only

`PrivilegesRequired=lowest`, without the override that would let a user choose an install for everyone. The folder is `{autopf}\Sunlit Earth`, normally `%LOCALAPPDATA%\Programs\Sunlit Earth`, apart from the data folder. The uninstall entry is written for the current user.

`AppId` is a GUID generated once and never changed, because it is what makes a later installer an upgrade rather than a second install.

### 3. Two pages

- The first page has one checkbox, "Create a desktop icon", off by default. Setup remembers the choice for upgrades. Its button reads "Install", which takes a line of script, since Setup does not rename the button when the ready page is off.
- The last page has "Launch Sunlit Earth", on by default and skipped in a silent install.

The welcome, folder, Start menu folder and ready pages are off. The Start menu entry is always created, as a single shortcut without a folder. "Start on login" is not offered, because the app has a switch for it. The installer is in English, like the app.

### 4. The installer is made from the verified archive

A new command does it:

```bash
cargo xtask installer --archive <zip> --out <dir> [--verify]
```

It unpacks the zip into a scratch directory and passes that directory, the version and the output name to `ISCC.exe`. The installer therefore holds the same files as the archive that `bundle --verify` has just proved, and the list of files stays in one place. The output is `sunlit-earth-<version>-windows-x86_64-setup.exe`. `AppVersion` keeps a prerelease suffix; the numeric version resource drops it.

The script is `assets/windows/sunlit-earth.iss`, using the icon already baked at `assets/icon/baked/sunlit-earth.ico`. The command runs on Windows only and names the missing tool when `ISCC.exe` is not found.

It is a command of its own rather than a part of `bundle`, so that bundling and `cargo xtask dist` do not start to need Inno Setup. `dist` makes no installer in this plan.

### 5. Verification installs for real

`--verify` installs silently into a scratch folder, renders one image from the installed copy, checks the uninstall entry and the Start menu shortcut, uninstalls silently, and checks that the program files, the entry and the shortcut are gone.

This writes to the real user's registry and Start menu, so it refuses to start when an installed copy is already registered. It is meant for the release runner.

### 6. Upgrades close the running app

`CloseApplications` stays at its default: Setup finds the app through Windows Restart Manager and asks to close it, and a silent install closes it without asking. `session_end.rs` handles the messages Restart Manager is expected to send, but that path has never been exercised, so step 1 tests it before anything is built on it.

`AppMutex` is not set. It would make Setup ask the user to quit the app by hand before the automatic route gets its turn.

`RestartApplications=no`: the app does not register itself for a restart, and the last page's checkbox starts it again. After a silent upgrade it stays closed until the user or the next login starts it.

`{app}\textures` is deleted before the new files are copied, so a texture that a release drops does not stay behind. Nothing else in the folder is deleted.

### 7. Uninstall

- If the mutex `sunlit-earth-app` is held, the uninstaller says that Sunlit Earth is running and will be closed, with OK and Cancel. On OK it sends `WM_ENDSESSION` to the `SunlitEarthSessionEnd` window and waits up to ten seconds for the mutex to go. If it does not go, the uninstaller asks the user to quit from the tray and offers Retry. A silent uninstall does not ask, and stops with an error if the app does not close.
- The `Run` value and its `StartupApproved` counterpart are removed only when the `Run` value's executable is in the folder being uninstalled. A Scoop or zip copy keeps its own startup entry.
- The uninstaller offers to delete the settings and data in `%LOCALAPPDATA%\SunlitEarth`, as a Yes or No question with No as the default. The question names the folder and says that it holds the settings, the caches and the generated wallpapers, the one on the desktop possibly among them, and that a Scoop or unpacked copy uses the same folder. It is asked only when the folder exists. A silent uninstall never asks and keeps the folder.
- Only that folder is ever deleted, after the app has closed. Locations moved elsewhere with the `SUNLIT_EARTH_*` variables are left alone.

The mutex, window class, `Run` value and data folder names now have a second user outside the Rust code. A test reads the `.iss` and compares them with the constants.

### 8. The update window knows about it

- `InstallKind` gains `Installer`: Windows, with `unins000.exe` and `unins000.dat` beside the executable. The Scoop check comes first.
- Its instruction is: "Download and run the installer. It closes Sunlit Earth and replaces this version."
- Its asset key is `windows-x86_64-installer`. When the release file lacks that key the button falls back to the download page, which already works, so app and website can ship in either order.
- Archive and Scoop copies keep their key and their instructions.

### 9. The release and the website

- `release.yml` runs the new command after "Bundle and verify" on the Windows job, and the publish job also copies `*-setup.exe`.
- `package-managers.yml` needs no change: its Windows pattern does not match the installer's name.
- In `sunlit-earth/website`, `scripts/write-release-data.py` has to write the `windows-x86_64-installer` key, and the download section should offer the installer first on Windows. How that script treats an asset name it does not know has not been checked. This must be settled before the first release that carries an installer, since a refusal there would block the website's deploy.

### 10. No code signing for now

The installer ships unsigned, like the zip, and SmartScreen will probably warn about it. Signing is a separate piece of work because it depends on an outside party:

- SignPath Foundation signs qualifying open source projects for free. It is shown as the publisher, every signing request needs an approval, and the project has to publish a signing policy.
- Azure Artifact Signing takes individuals only from the United States and Canada, and organizations also from the EU and the UK. It does not remove the SmartScreen warning at once.

If signing comes, the executable is signed before it is bundled and the installer after it is built. Decision 4 leaves room for both.

## Not part of this plan

- Signing, and a winget package.
- Updating in place, which the roadmap has as its own item. A silent run of this installer would be a candidate for its Windows half.
- An install for all users.
- An Arm64 build. There is no Arm64 Windows binary to package.

## Steps

1. A minimal `.iss`, built by hand, to test the assumption in decision 6: install, start the app, and run the installer again, once with the window shown and once started hidden in the tray. If Restart Manager does not close the app cleanly, the installer uses the uninstaller's route from decision 7 and this plan is amended.
2. The full script: pages, shortcuts, the texture cleanup, and the uninstaller's code.
3. `cargo xtask installer` with `--verify`, and the test that compares the names in the script with the Rust constants. The mutex name is a literal in `app.rs` today and becomes a constant.
4. `InstallKind::Installer`, its instruction and its asset key.
5. `release.yml`, followed by a `workflow_dispatch` dry run on the branch.
6. The website's script and download section, as a pull request there.
7. Documentation: `docs/usage.md` for installing, upgrading and uninstalling, `docs/testing.md` for the release step, `docs/platforms.md` for the Windows part, `docs/roadmap.md`, and the command in `CLAUDE.md`. `README.md` still says there is no installer, and it and `CHANGELOG.md` change only with the user's permission.

## Departures

1. **Restart Manager cannot close the app, so Setup uses the uninstaller's route (decision 6, step 1).** With the window shown, `RmShutdown` failed with error 351 after 11 ms, and Setup asked the user to close the app by hand. With the app started hidden it failed the same way after 5 s. Every window of the app answers `WM_QUERYENDSESSION` with yes except wgpu's hidden `wgpu Device Class` window, which did not answer within 3 s, and Restart Manager gives up on an application with a window like that. `session_end.rs` itself works: `WM_ENDSESSION` sent to its window ends the app in 0.15 to 0.46 s. Setup therefore does in `PrepareToInstall` what decision 7 describes for the uninstaller: it asks with OK and Cancel, sends the message and waits up to ten seconds, and a silent install does not ask. It does so only when the executable in the target folder is in use, so a copy running from another folder is left alone. On Cancel nothing is installed. `CloseApplications` keeps its default behind that, for anything else that holds the files.
2. **"Running" is the mutex or the listener's window (decision 7).** The app holds the mutex in tray mode only. Started with `--mode window` it would have been missed, and its files and data folder removed underneath it. Setup and the uninstaller also wait until the executable can be opened for writing, because the process outlives its mutex and its windows by a moment.
3. **The data folder is checked once more before it is deleted (decision 7).** The question is asked before the program files are removed and the folder is deleted after them, so another copy can be started in between. The uninstaller then keeps the folder and says so.
4. **`--verify` also refuses where the Start menu already has a Sunlit Earth shortcut without an uninstall entry (decision 5).** The trial install would replace that shortcut and then delete it. Cleaning up after a failure removes the entry and the shortcut only when they point into the scratch folder.
5. **The first page's text is the installer's own (decision 3).** Setup's default says "then click Next", and the button says Install.
6. **An installer unknown to the website does not block its deploy (decision 9).** `write-release-data.py` refuses a release that lacks one of its seven archives, and gives every other file named after the release a key made from its name. Unchanged, it would write the installer as `windows-x86_64-setup.exe`, which the app ignores, so an installed copy would get the download page. The change that writes `windows-x86_64-installer` and offers the installer first is still wanted before the first release that carries one. It is written as a patch; the pull request in `sunlit-earth/website` that step 6 asks for has not been opened and is pending the user's approval.
7. **Yes to the data question keeps the `vm` folder (decision 7).** The xtask's VM image store is `%LOCALAPPDATA%\SunlitEarth\vm` by default, so deleting the whole folder would have taken tens of GiB of images from whoever develops the app. The uninstaller deletes everything in the folder except `vm`, removes the folder itself only when it is then empty, and says in its question that the images are kept when there are any. Links are still removed without following them, and a `vm` that is a link stays.
8. **Textures are cleaned up after the copy, not before it (decision 6).** With the deletion first, an upgrade that was cancelled or failed left the installed app without any textures. Setup now deletes nothing before the copy, notes every file it ships, and removes the other files under `{app}\textures` once all files are in place. Cancel is off while files are copied (`AllowCancelDuringInstall=no`), because Inno Setup does not restore files it has already replaced. A file that cannot be replaced can therefore still leave a mix of both versions. It is complete when both have the same set of textures. When the new version adds some, they can be missing, and the app then draws the placeholder grid. Running the installer again repairs both.
9. **An upgrade closes only the copy in the program folder (decision 6, departure 1).** Setup asked for every listener window, so with the installed copy and a portable one running it closed both. It now compares the executable of each window's process with the one in `{app}`, with links resolved on both sides. It also acts whenever that executable is in use, not only when the mutex or a window is there as well, so a copy that is still starting or a `render` from the command line stops an upgrade before the copy rather than in the middle of it.
10. **The data question comes before the app is closed (decision 7).** Asked after the closing, it left time to start the app again, and the uninstaller then removed the files from under it. The closing is now the last step before the removal, with its own question when the app is running, and without it nothing is removed. The check in departure 3 stays for a copy started during the removal.
11. **`--verify` also refuses while the app is running (decision 5).** The trial's uninstaller closes any running copy, a developer's own included. The command looks for a process named after the app and for its mutex before it compiles anything. A renamed executable in `--mode window` holds neither and is not noticed.
12. **The Start menu entry is a choice too (decision 3).** At the user's request, on 2026-12-27 after the second review: a checkbox above the desktop icon's, on by default. Unticking either box in an upgrade removes the shortcut, which Inno Setup would leave in place, but only when the previous install had created it.
13. **The first page names the app and its version, and the wizard shows the app's icon (decision 3, departure 5).** At the user's request: the heading is "Install Sunlit Earth" with the version, instead of Setup's "Select Additional Tasks", and the one sentence directly below it says that no administrator rights are needed. The label Setup has above the choices is hidden and the choices take its place, so no gap is left. The icon replaces Inno Setup's box in the corner and on the last page, from the PNGs already baked. Setup stretches the last page's picture over a tall area, so the script makes that area square.

## Validation

Automated:

- Unit tests for `kind_of`: an installed copy is `Installer`, a Scoop copy stays `Scoop`, and a folder without the uninstaller stays `Archive`.
- Tests for the asset key and the instruction, and for the fallback to the download page.
- `cargo xtask installer --verify` on the release runner.
- `cargo test`, `cargo clippy --all-targets` and `cargo fmt --check`.

By hand in the Windows guest, which starts clean on every boot:

- Install as a standard user: no UAC prompt, two pages, the app in the Start menu and under installed apps.
- The desktop icon appears only when chosen, and an upgrade keeps the choice.
- Upgrade while the app runs, with the window shown and hidden: it closes, the files are replaced, the settings are kept.
- Uninstall while the app runs, with "Start on login" on: the app closes, and the files, shortcuts and startup entry are gone.
- Uninstall answering No, then Yes, to deleting the settings and data: the folder stays, then goes. A silent uninstall keeps it.
- Uninstall while the startup entry points to an unpacked copy: the entry stays.

The guest renders in software and has no real GPU, so it proves the installer and not the app's performance.

Reviews, each by a fresh reviewer that ran the gates itself:

- **Round 1** (the plan through departure 6): two major, five minor. Yes to the data question deleted the xtask's VM images (departure 7), and an upgrade that was cancelled or failed left the app without textures (departure 8). An upgrade closed a portable copy along with the installed one (departure 9); an app started while the data question was open lost its files while running (departure 10); `--verify` closed a developer's running copy (departure 11); the readme that is installed described only the zip, and now serves both; departure 6 did not say that the website's pull request is still to be opened. All fixed, and each scenario was repeated in the guest against the fixed installer, together with the plain install, upgrade, uninstall and silent runs. The claim in `docs/platforms.md` that `config.toml` survives an upgrade with the window shown had been made without a config file in that case; it now rests on one the app wrote itself.
- **Round 2** (the plan through departure 11): no major, two minor. The documentation said that nothing is missing after a failed upgrade, which is false when the new version adds textures; the texts now say what happens. A read-only executable was reported as a running app; the messages now name that possibility, which is a change of wording only. Installing the executable after the textures would leave the old version usable in more of the failed upgrades and was not tried.

## Sources

- Inno Setup: [PrivilegesRequired](https://jrsoftware.org/ishelp/topic_setup_privilegesrequired.htm), [DisableReadyPage](https://jrsoftware.org/ishelp/topic_setup_disablereadypage.htm), [CloseApplications](https://jrsoftware.org/ishelp/topic_setup_closeapplications.htm), [AppMutex](https://jrsoftware.org/ishelp/topic_setup_appmutex.htm), [constants](https://jrsoftware.org/ishelp/topic_consts.htm), [downloads](https://jrsoftware.org/isdl.php), [license](https://jrsoftware.org/files/is/license.txt)
- [GitHub's Windows Server 2025 runner image](https://raw.githubusercontent.com/actions/runner-images/main/images/windows/Windows2025-VS2026-Readme.md)
- Signing: [Microsoft's overview of the options](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options), [SignPath Foundation's terms](https://signpath.org/terms)
