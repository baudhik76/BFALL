# BFALL for Windows

BFALL is a Windows-ready distribution of Freefall. It keeps the original MIT license and Freefall's voice, screen, cursor, and desktop automation features.

## Downloads

Releases are published at:

**https://github.com/baudhik76/BFALL/releases**

Each release includes:

- `BFALL-windows-x64.msi` - standard Windows installer
- `BFALL-windows-x64-portable.zip` - no-install portable package
- `SHA256SUMS` - download checksums

## Install

Download the MSI and run it. Windows may show an unsigned-package warning because the MSI is not yet code-signed.

The portable package can be downloaded, extracted, and started with:

```powershell
.\freefall.cmd
```

## Start and stop

- Start BFALL from the Start menu or run `freefall.cmd`.
- Press `Ctrl+Shift+Space` for the BFALL talk shortcut.
- Press `Esc` twice to stop an active task.

## Configuration

Run BFALL once and configure it through the Start menu prompt or set a model provider key in the same terminal session:

```powershell
$env:OPENAI_API_KEY = "your-key"
freefall-windows --text "show me a dry run"
```

No key is required for the offline demo:

```powershell
freefall-windows --fake --text "show me a dry run"
```

## Permissions and errors

On Windows:

- Microphone: allow BFALL in **Settings > Privacy & security > Microphone**.
- Screen sharing: BFALL asks for consent before sharing a screen or app.
- Authentication: hosted-provider keys must belong to the provider selected in BFALL.
- Elevated windows: Esc hooks may not receive input while an administrator window is in the foreground. Focus a normal window before stopping.

If a command does not run, open BFALL in a terminal and read the error shown on screen or in `stderr`.

## Troubleshooting

```powershell
freefall doctor
```

If the MSI is missing from `%PATH%`, open a new terminal after installation and try:

```powershell
freefall-windows --text "show me a dry run"
```

## Source and license

BFALL keeps the upstream Freefall source and license. See [LICENSE](LICENSE).
