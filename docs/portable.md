# Portable version for Windows

Download `Sotto-<version>-windows-x64-portable.zip` from a release, unpack it into a writable folder, and run `Sotto.exe`. No installer is required. The machine must have the Microsoft Edge WebView2 Runtime.

A `portable.flag` file next to the EXE enables portable mode. Settings, window size, models, history, and logs are stored in a sibling `data` folder.

Run `.\bin\sotto.exe --help` from the extracted folder to use the included [command line](cli.md#choose-a-profile). It uses the portable profile. The ZIP leaves `PATH` unchanged, so a bare `sotto` command could select an installed copy.

API keys stay in the Windows Credential Manager: on another machine they must be entered again. Autostart is not registered in portable mode.

To update, right-click the tray icon, choose **Quit** in the system menu, and replace the app files from the new ZIP, keeping `data` and `portable.flag`. The update installer is disabled in portable mode. The installed copy and the portable copy must not run at the same time.

## Building

After a Windows release bundle build, run the following from the repository root. The bundle hook prepares `bin\sotto.exe` alongside the desktop build.

```powershell
./scripts/build-portable.ps1 -BinaryDirectory ./desktop/src-tauri/target/release -OutputPath ./artifacts/Sotto-portable.zip
```

If `--target` is used, add the target triplet to the build directory path. The script packs both executables, the DLLs, licenses and the mode marker. The release workflow attaches the ZIP to the release draft.
