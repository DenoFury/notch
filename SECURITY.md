# Security

## Reporting a problem

If you find a security issue, please use GitHub's **"Report a vulnerability"** button on the Security tab of this repository. That keeps the report private until it's fixed. Please don't open a public issue for it.

Notch is a hobby project provided **as is**, without warranty (see [LICENSE](LICENSE)). Reports are welcome and handled as time allows.

## What Notch does on your PC

So you can judge it yourself:

- **Runs as you, never as administrator.** It installs to `%LOCALAPPDATA%\Programs\Notch` and keeps its data in `%APPDATA%\Notch`.
- **Reads, never writes:** Windows' notification store (to mirror notifications), media sessions, the battery, and which apps use the microphone or camera.
- **Keyboard:** while the Notch taskbar replaces Windows' taskbar, a keyboard hook handles **Win+1…9** for the bar's apps. It records nothing, and every other key is passed on untouched.
- **Tray icons:** with the Notch taskbar on, Notch receives what apps tell the tray and passes all of it on to Windows Explorer.
- **Windows' taskbar** is hidden only if you turn that on. Its previous state is saved first and restored when Notch closes, by a small guard process if Notch crashes.
- **Clipboard history** (text and pictures) is encrypted with your Windows account (DPAPI). Copies marked by password managers are skipped.
- **Screen recording** starts only when you click Record. The microphone is off unless you turn it on in Settings.

## Network

- No telemetry, accounts or ads. Outgoing requests go only to the services listed in the README's Privacy section, over HTTPS, with certificates checked by Windows.
- **Send to phone** starts a small web server on your local network only after you click its widget, and stops 10 minutes after the last use. The address carries a random 80-bit code.
  - The connection is **not encrypted** (plain HTTP on your network), so use it on networks you trust.
  - Received files get Windows' "downloaded from the internet" mark, so SmartScreen checks them before they can run. Notch never opens them by itself.
  - File names are cleaned: no folders, invisible direction characters or reserved names, and nothing is overwritten. There's a size limit, and 2 GB of disk is always kept free.
  - Your recent copies are only shown on that page if you allow it in Settings.

## Updates

- Notch asks `api.github.com` for this repository's latest release once a day. The request carries no data about you.
- A release must contain `Notch-Setup.exe` and `Notch-Setup.exe.sig`. The `.sig` file holds the version, the installer's SHA-256 and an **Ed25519 signature** over both.
- The public key is built into the app (`src/services/updater.rs`). The private key never leaves the developer's PC, so a compromised GitHub account or a swapped download can't produce an update the app accepts.
- An update is refused if the signature doesn't verify, if the download's SHA-256 differs, if the signed version isn't newer or isn't the release's, or if the file changed on disk before it was started.
- Setup first checks that Windows lets the new version start. Only then does it replace the old one, so a blocked or broken update never leaves you without a working Notch.
- Updates only run in the installed app, never in a copy you built and run from another folder. They can be turned off in Settings › About.

## Setup

Setup is Notch itself under another name. It loads DLLs only from Windows' own folder, never from the folder it was downloaded to.

The installer is not code-signed, so Windows SmartScreen warns on the first run. You can always build it yourself from this source.
