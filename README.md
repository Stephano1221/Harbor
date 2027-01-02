# Harbor Backup

A Windows desktop app for automatic, one-way folder backups. Harbor keeps the current copy as ordinary files. You can open those files in Explorer without Harbor. Prior versions live in a separate folder on the destination.

![Backups Page](images/backups_dark_theme.png)

**Start here** — Download **HarborSetup-v…-windows-x64.exe** from [GitHub Releases](https://github.com/Stephano1221/Harbor/releases/latest). Choose a writable folder for **Harbor.exe** and **harborctl.exe**. Setup installs for your Windows account and offers Start menu and desktop shortcuts, launch at sign-in and the option to open Harbor when setup finishes.

Selecting launch at sign-in replaces any previous Harbor sign-in entry. Leaving it unchecked keeps your current setting. You can change it later in Preferences.

Uninstalling keeps your data by default. Removing settings and jobs also removes all job indexes. You can clear indexes or run history separately. Selecting all three and confirming deletes everything in `%LOCALAPPDATA%\Harbor`. Backup destinations and profiles outside that folder are untouched. Silent uninstalls keep all profile data.

Standalone downloads are also available. Rename the desktop executable to **Harbor.exe** and open it. A fresh profile starts with no jobs. **harborctl.exe** runs the same engine from PowerShell and can host the scheduler.

**Appearance** — Harbor opens in **Dark** by default. Select **Light** or **Dark** near the bottom of the sidebar at any time. Harbor remembers the choice for this profile.

**Upgrading from an earlier version** — Let active jobs finish, then use **Preferences → Quit Harbor** before replacing the application. Left-click a sailboat in the Windows notification area to reopen a hidden window. Follow the [update instructions](docs/WINDOWS.md#updates) to replace the executable. Keep your existing profile, including any portable `HarborData` directory. Launch the new **Harbor.exe** and check that the version matches the newly downloaded one in **Preferences → Updates**.

## Try a backup

![New Backup Page](images/new_backup_dark_theme.png)

1. Put a few test files in a new folder. Choose a separate, empty destination, ideally on another disk.
2. Click **New backup** or press **Ctrl+N**, enter a name, then select both folders. Open **Schedule** and choose **Manual** for the first trial. The desktop default, **On change**, can start copying shortly after you save.
3. Choose **Preview** and check the paths and actions. Preview reads the two folders and records a plan in the local profile. It leaves both trees unchanged.
4. Choose **Save backup**, then **Run now**. Open **Run history** to see the result. Click **Verify** to compare against the live source. **Check copy** reads the destination against the last backup’s recorded hashes and can work while the source is offline.
5. Change a source file, back up again, then open **Versions**. Restore the old file into another empty folder and check it. Once satisfied, edit the schedule.

![Backup Job](images/backup_job_dark_theme.png)

Harbor opens one desktop per Windows session. Launching **Harbor.exe** again brings the same window forward, including when hidden or minimized. It keeps the current profile and any unsaved draft.

**Preferences → General → Desktop** has two independent launch options, both off by default. **Launch Harbor when I sign in to Windows** registers this executable and profile for your Windows account. **Start Harbor in the tray** hides the window and taskbar button on launch, including manual launches. Enable both to start quietly at sign-in. Click **Save changes** to apply your choices. Click the tray icon or launch Harbor again to open the window.

Closing the window normally leaves the scheduler running in the notification area. To exit when you close the window, open **Preferences → General → Desktop**, clear **Keep Harbor running in the tray when the window closes** and click **Save changes**. You can always exit with **Quit Harbor** in Preferences or the notification menu. Automatic jobs need a running desktop instance, `harborctl watch`, or the [optional service](docs/WINDOWS.md). The installer leaves services unchanged.

## What is protected

- By default Harbor verifies staged writes, saves replaced files, keeps files that disappeared from the source, and preserves newer destination files. Review warnings about preserved files. An apparently newer bad copy can otherwise remain in place.
- **Delete** is permanent. Start with **Keep** or **Archive**. Review plans and thresholds first. Do not use a folder full of unrelated files as a destination.
- Each file is published separately. A failed run can leave some files updated. A version on the same disk cannot protect against loss of that disk. Keep an independent second copy, test restores and keep the profile safe.
- The destination’s `.harbor-data` directory holds versions and transfer data. The local profile, normally `%LOCALAPPDATA%\Harbor`, holds configuration, logs, ownership, hashes and indexes. Keep both outside other jobs’ reach. The copies and logs are unencrypted. Only use trusted configuration and folders.

## Requirements and limits

Harbor supports **Windows 10 and 11 x64**. Linux builds may be provided but haven't been tested yet. The desktop uses the [Microsoft Edge WebView2 Runtime](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution). The CLI does not need WebView2. The executables are unsigned.

It does not target Windows Vista, 7, 8 or 8.1. [Feature coverage](docs/FEATURES.md) describes supported cases and important differences. [Validation](docs/VALIDATION.md) distinguishes exercised paths from integrations that still need testing on the intended hardware.

## Documentation

| Task | Read |
| --- | --- |
| Set up schedules, filters, limits, alerts, verification or recovery | [User guide](docs/GUIDE.md) |
| Look up keys and defaults in the Advanced editor | [Settings reference](docs/OPTIONS.md) |
| Configure a portable profile, service, SMB, VSS, email or updates | [Windows operations](docs/WINDOWS.md) |
| See how the engine, OS code and replaceable UI fit together | [Architecture](docs/ARCHITECTURE.md) |
| Compare features and review test coverage | [Feature coverage](docs/FEATURES.md) · [Validation](docs/VALIDATION.md) |

## Coding
If you want to modify the code yourself, follow the below steps:

1. Install <a href="https://www.rust-lang.org">Rust</a>. You can find instructions on how to do this <a href="https://www.rust-lang.org/learn/get-started">here</a>.
2. Install an IDE of your choice (such as <a href = "https://code.visualstudio.com">Visual Studio Code</a> with the <a href="https://marketplace.visualstudio.com/items?itemName=rust-lang.rust-analyzer">rust-analyzer</a> and <a href="https://marketplace.visualstudio.com/items?itemName=vadimcn.vscode-lldb">CodeLLDB</a> extensions)
3. <a href="https://docs.github.com/en/repositories/creating-and-managing-repositories/cloning-a-repository">Clone</a> the repository to your computer.
4. Open the repository in your IDE and begin writing!

### Building
Requirements (for Windows builds):
1. An up-to-date stable Rust MSVC toolchain for `x86_64-pc-windows-msvc`
2. Visual Studio C++ Build Tools
3. A Windows SDK

To create an executable file, build the code by running:

```shell
cargo build --workspace
```

By default, the dev profile will be used, which has quicker build times, but the resulting executable will be slower.

To build a more optimised executable, run:

```shell
cargo build --release --workspace
```

To package the Windows release binaries, install Inno Setup 6.3 or later in the 6.x series and run this from the repository root in PowerShell. Use the version from `Cargo.toml`. The installer is written to `dist`.

```powershell
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" /DVersion=0.2.0 scripts/Harbor.iss
```

For more information on building, visit the <a href="https://doc.rust-lang.org/cargo/commands/cargo-build.html">Cargo Book</a>.

### Testing
Unit tests are inside the file that they are testing. Integration tests are in the `tests` folder, on the same level as the `src` folder.

You can run all tests using:

```shell
cargo test --workspace --include-ignored --no-fail-fast
```

To run only library tests, run:

```shell
cargo test --lib --workspace --include-ignored --no-fail-fast
```

To run only doc tests, run:

```shell
cargo test --doc --workspace --include-ignored --no-fail-fast
```

For more information on running tests, visit the <a href="https://doc.rust-lang.org/cargo/commands/cargo-test.html">Cargo Book</a>.
