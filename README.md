# Claude Desktop Profile Switcher

Run Claude Desktop (Windows, MSIX install) under several profiles, each with its own sign-in, side by side.

Each profile is a separate Electron user-data folder at `%LOCALAPPDATA%\Claude-Profiles\<name>`, launched with
`claude.exe --user-data-dir=<folder>`. The default Claude Desktop data (`%LOCALAPPDATA%\Claude-Data`) is never touched.

## GUI app

`ClaudeProfileSwitcher.exe` (source in `claude-profile-switcher/`, Rust + egui):

- Lists the default profile and every named profile, with a live running indicator and disk size
- Launch / Focus, Stop, create a new profile (type a name, Enter)
- **More** menu: desktop shortcut, open folder, rename, delete (only when stopped)

Shortcut / CLI mode, no window:

```powershell
ClaudeProfileSwitcher.exe --launch personal   # named profile
ClaudeProfileSwitcher.exe --launch            # default profile
```

Build: `cd claude-profile-switcher; cargo build --release`

## Script

`Start-ClaudeProfile.ps1 [name]` does the same launch without the GUI.

## Notes

- A new profile starts empty; Cowork downloads its own VM bundle (~8 GB) the first time it is used there.
- If browser sign-in hands back to the main window instead of the new profile, use email-code sign-in in the profile window.
