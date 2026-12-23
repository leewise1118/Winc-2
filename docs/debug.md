# Debugging with LLDB in Winc

[简体中文](debug.zh-CN.md) · [Starter configuration](../crates/winc-config/debug.example.jsonc)

This guide covers LLDB and CodeLLDB with `.winc/debug.json`. The optional built-in debugger uses the `debug` list in `.winc/run.json` and requires the terminal and debugging modules. Each debugger keeps separate configurations and breakpoints. With the VS Code keymap, F5 and F9 follow the active session. If you enabled the built-in module, open the native LLDB panel before starting an LLDB session.

## Stop at your first breakpoint

1. Open your project folder in Winc. Build a debug executable with source symbols. For example, compile a small C++ program with `clang++ -g -O0 main.cpp -o demo` or use `cl /Zi /Od /EHsc main.cpp /Fe:demo.exe` from an MSVC developer prompt. Keep the matching PDB next to the Windows executable.
2. Install an LLVM distribution containing `lldb-dap`. Make it visible on Winc's `PATH`, or set its absolute path in your **user** `config.json`. For instance, use `{"debug":{"lldbDapPath":"C:/Program Files/LLVM/bin/lldb-dap.exe"}}` on Windows. An explicit override takes priority. Without it, Winc also looks for `lldb-vscode`, the default Windows LLVM installation or the macOS tool returned by `xcrun`.
3. Press **F5** to create the project's `.winc/debug.json` if it is missing. The `</>` button in the bottom Debug panel opens the same file. Set `program` to your actual executable, including `.exe` on Windows, and save. A minimal launch configuration for the first example is shown below.
4. Press **F9** on an executable line or click the breakpoint gutter beside the line number. Choose the configuration from the toolbar menu, then press **F5**. Review the executable, working directory, arguments, environment and LLDB commands before approving the launch. Winc asks again when the effective launch configuration changes.
5. When execution pauses, choose a thread in **Frames** and click a frame to open its source and inspect its variables. Press **F10** to step over the line or **F5** to continue.

```json
{
  "configurations": [
    {
      "name": "Demo",
      "type": "lldb-dap",
      "request": "launch",
      "program": "${workspaceFolder}/demo",
      "cwd": "${workspaceFolder}",
      "args": ["--verbose"],
      "stopOnEntry": false,
      "console": "internalConsole"
    },
    {
      "name": "Pick a local process",
      "type": "lldb-dap",
      "request": "attach"
    }
  ]
}
```

## Configure a session

Each configuration needs a unique name. The file accepts JSON comments. Relative program paths and `cwd` resolve from the project root. The default working directory is the project root. Pass each argument as a separate string. The `env` object overrides environment variables. Keep secrets out of project configuration, LLDB commands and saved settings.

You can use `${workspaceFolder}`, `${workspaceFolderBasename}`, `${file}`, `${fileDirname}`, `${fileBasename}` and `${fileBasenameNoExtension}` in paths, arguments, environment values and command lists. File variables require a saved current file on the same host. Both `initCommands` and `preRunCommands` contain LLDB commands and can execute code. Inspect the entire configuration before trusting a project.

- **Interactive input.** For a local launch, set `"console": "integratedTerminal"`. Click the Terminal view to send keystrokes to the program. On Windows, Winc starts the program suspended in ConPTY and attaches LLDB before resuming it. On Unix, the adapter must support DAP `runInTerminal`. The default `internalConsole` shows adapter output. Use the Console input for expressions and LLDB commands, not program stdin.
- **Attach.** Select the second configuration above and press **F5**. Filter by name or PID, select a row and press Enter. Escape cancels. You can instead specify a positive integer `pid` or a `program` name in the attach configuration. Use a PID for processes with identical names. Confirm the target and ensure your account has permission to debug it. Stop requests a detach for attached targets and termination for programs started by Winc.
- **WSL and SSH.** Open the folder on the target host in Winc and install `lldb-dap` on that host's login `PATH`. Build the program there and use paths from that environment. For example, use `/home/me/demo` and `/home/me` for a Linux executable and its working directory. Use `internalConsole` and specify a PID or program explicitly for remote attach. The local process picker and interactive terminal apply to local targets. Check the source paths recorded in debug symbols if the remote build tree differs from the open folder.

Each window has one active debug session. While idle, select a configuration and use **+** or **F5** to launch it. During a session, **+** and the session menu list configurations. Choosing one ends the current session before starting the selected one.

Use the winc-pty helper from the same build as Winc (PTY protocol 16). The approval dialog hides environment values. Check them in the project configuration before approving. Older adapters such as LLVM 18 may omit memory access. In that case Winc disables writes and reports the missing capability.

**Windows Rust threads.** If LLVM 22 exits when inspecting another thread in a Rust MSVC program, try adding `"initCommands": ["settings set plugin.symbol-file.pdb.reader dia"]` to that launch configuration. This requires an LLDB build with DIA support. Some Rust types may still report incomplete symbols. Remove the command if your build does not support it.

## Arrange and inspect

The debug controls stay in the bottom panel. Closing the panel hides the controls. To end the session use **Shift+F5**. In the default layout Frames and Breakpoints occupy the left sidebar. The bottom panel contains Modules and Memory in one tab group, Variables in another, and Console and Terminal in a third.

Drag a tab onto another tab to merge them, or onto a pane body to split. Drop near the left, right or bottom edge to move a view. You can also right-click a tab to split, merge or hide it. Drag dividers to resize groups. The toolbar's `⋯` menu restores hidden views, switches to the VS Code layout or resets the layout. Winc saves the layout and source breakpoints with the workspace.

- **Breakpoints.** Right-click a source breakpoint to change its condition, hit count or log message, disable it or remove it. An enabled breakpoint still needs to be verified by LLDB. Exception filters are supplied by the adapter.
- **Variables and Watch.** Expand a scope or a structured value to load its children. Add a watch to evaluate it in the selected frame. Winc keeps a separate watch list for each configuration name while the workspace is open. Switching back restores expressions and discards old results. Identical expressions share one evaluation per refresh. Right-click a variable for editing or memory inspection when the adapter provides these features. Evaluating an expression can affect the running program.
- **Memory.** While paused, enter a hexadecimal address or pointer expression and press Enter. Use the width and grouping buttons for 8, 16 or 32 bytes per row and groups of 1, 2, 4 or 8. Narrow panes wrap into shorter rows. The wheel moves through memory. Compare hex and ASCII side by side. Changed bytes are highlighted. If the adapter supports writes, click a byte, enter two hex digits and press Enter. This modifies the target immediately. Use only addresses you intend to change.
- **Modules.** Filter loaded images by name or path. Each row includes the reported address range and symbol status, when available. Refresh to request another list.
- **Console.** Try a local variable name at a breakpoint. For adapters using LLDB's default command prefix, enter <code>&#96;bt</code> to request a backtrace. The available commands and expression language depend on the adapter.

## Default shortcuts

| Action | Windows / Linux | macOS |
| --- | --- | --- |
| Open Debug | Ctrl+Shift+D | Cmd+Shift+D |
| Open Console | Ctrl+Alt+Y | Cmd+Option+Y |
| Start or continue | F5 | F5 |
| Pause | F6 | F6 |
| Toggle breakpoint | F9 | F9 |
| Step over / in / out | F10 / F11 / Shift+F11 | F10 / F11 / Shift+F11 |
| Restart | Ctrl+Shift+F5 | Cmd+Shift+F5 |
| Stop | Shift+F5 | Shift+F5 |

Use the command palette and search for “Debug” if your keyboard or keymap overrides a shortcut. For launch errors, inspect Console first. For an unverified breakpoint, check that your executable and symbols match the saved source, then rebuild with optimisation disabled. Memory access, variable editing, exception filters and module metadata depend on adapter capabilities and target permissions.
