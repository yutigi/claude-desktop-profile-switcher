# Claude Desktop Profile Switcher

Run multiple Claude Desktop profiles side by side on macOS and Windows. Each profile has its own sign-in and data folder.

| Platform | Claude Desktop install | Named profile folders |
| --- | --- | --- |
| macOS | Claude.app registered with macOS | `~/Library/Application Support/Claude-Profiles/<name>` |
| Windows | MSIX package | `%LOCALAPPDATA%\Claude-Profiles\<name>` |

## GUI app

Run the GUI from the repository root with `cargo run --release`.

- Lists the default profile and every named profile, with a live running indicator and disk size
- Launch / Focus, Stop, create a new profile (type a name, Enter)
- **More** menu: desktop shortcut, open folder, rename, delete (only when stopped)

To launch a profile without opening the switcher window, run either command from the repository root.

```sh
cargo run --release -- --launch personal
cargo run --release -- --launch
```

Desktop shortcuts use `.command` files on macOS and `.lnk` files on Windows. Keep the built switcher binary at the path where you created its shortcuts.

## Windows script

`Start-ClaudeProfile.ps1 [name]` does the same launch without the GUI.

## Notes

- A new profile starts empty; Cowork downloads its own VM bundle (~8 GB) the first time it is used there.
- If browser sign-in hands back to the main window instead of the new profile, use email-code sign-in in the profile window.
