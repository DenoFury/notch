# Notch

**A free island for the top of your Windows screen, plus a dock-style taskbar, desktop widgets and a video wallpaper.**

Notch sits at the top of your screen as a small black pill. It shows what's playing, pops up when you change the volume or a notification arrives, and opens into a card with your music, reminders, files, clipboard, quick controls and widgets when you rest the pointer on it.

![Notch on the desktop: the island with a song playing, a day clock, desktop widgets and the Notch taskbar](docs/screenshots/hero.png)

- **Free and open source.** No account, no ads, no telemetry.
- **Small.** One 2 MB file, written in Rust. It needs 15 to 35 MB of memory and next to no processor time. See [Performance](#performance).
- **Asleep until something happens.** It reacts to Windows instead of checking things over and over.

## Download

Get **`Notch-Setup.exe`** from the [latest release](../../releases/latest) and run it. No admin rights are needed: Notch installs for your user only.

- On the first run Windows may show **"Windows protected your PC"**, because the installer isn't code-signed. Click **More info → Run anyway**.
- If **Smart App Control** is on (Windows Security › App & browser control), Windows may block Notch entirely. Setup tells you if that happens and leaves nothing half-installed.
- **Updates:** Notch looks at this repository's releases once a day and asks before installing a new version, or installs it by itself if you choose that in Settings › About. Every update must carry the developer's signature.
- **To remove it:** Windows Settings › Apps › Installed apps › Notch › Uninstall. Windows' own taskbar comes back as it was.

Made for 64-bit Windows 11. Most of it should also work on Windows 10, but that hasn't been tested.

---

## Features

### The island

At rest it shows the song that's playing, with its cover, a visualizer and a soft glow in the colours of the cover. While a timer, a download, a call or a recording is running, it shows that too. Rest the pointer on it, or click it, and it opens. Scroll on it to change the volume.

**Popups** appear in the island and step aside on their own:

- volume, brightness, Caps Lock and Num Lock
- battery: charging, unplugged, low, full
- Windows notifications: click one to open its app
- reminders with Snooze and Done, and the end of a timer
- **microphone and camera in use**, plus an orange or green dot beside the island while they are
- headphones, speakers or Bluetooth audio connecting
- downloads from your browser, then **Open** and **Show** when the file is done

![Brightness, notification, battery, camera and reminder popups](docs/screenshots/popups.png)

**Do Not Disturb** holds back notification popups: with a switch, between hours you choose, or during events in your calendar. Reminders still come through.

**Make it yours**

| Option | Choices |
|---|---|
| Shape | an island that floats, or a notch that hangs from the edge |
| Position | top centre, left or right |
| Screens | your main screen, every screen, or the screen you're working on |
| Surfaces | black, graphite, glass, white, midnight, ocean, forest, plum, sand, frost |
| Accents | 11 colours, or the colour of the album cover |
| Volume bar | bar, thin, segments or dots |
| Pet | a small cat in four coats that sits beside the island |
| Privacy | hide Notch from screenshots, recordings and screen sharing |

It gets out of the way of full-screen apps and games.

### Home

The song, the week and your next calendar events, reminders, timers and a quick look at the PC. Type reminders the way you'd say them: `20m tea`, `19:30 call mum`, `tomorrow 9:00 dentist`.

![The Home tab](docs/screenshots/home.png)

### Music

Album art, seek bar, controls and volume, with **synced lyrics** that highlight the line being sung. It works with any app that shows up in Windows' media controls: Spotify, browsers and most media players.

![The Music tab with synced lyrics](docs/screenshots/music.png)

### Shelf

- **Files:** drag files onto the island to keep them at hand, then drag them out again, open them or show them in their folder. Screenshots, recordings and files from your phone land here too.
- **Clipboard history:** text **and pictures**, with search and pins. It's encrypted for your Windows account, and copies from password managers are skipped.
- **Snippets:** star a copy to keep texts you paste often.

![The Shelf tab: files and clipboard history](docs/screenshots/shelf.png)

### Controls

Volume and brightness, **Wi-Fi, Bluetooth, Night light, Mute, Mic off** and Do Not Disturb. Take a screenshot of one or all screens, snip, or **record the screen** to MP4, with your microphone if you like. Keep apps, files and folders you open a lot in the slots beside them.

![The Controls tab](docs/screenshots/controls.png)

### Widgets

20 widgets. Right-click one to move or change it, or to **put it on the desktop**.

| Widget | Shows |
|---|---|
| Weather | now and the next hours |
| System | CPU, memory, disk and network speed |
| World clock | up to three cities |
| Progress | how far through the day, week, month and year you are |
| Sun and moon | sunrise, sunset and the moon's phase |
| Air quality | European index, PM2.5, PM10 and UV |
| Prices | crypto, stocks and currencies, with alerts like `BTC-USD>70000` |
| Exchange rates | European Central Bank rates |
| Today | your calendar from its private `.ics` link (Google, Outlook…) |
| To-do and Note | a task list and a scratch note |
| Countdown | days left until a date |
| Calculator | quick sums, `15% of 80` too; Enter copies the result |
| Websites | whether your sites are up, with an alert when one goes down |
| Ping | latency, jitter and packet loss |
| Batteries | this PC and Bluetooth devices that report theirs |
| Screen time | time at the PC today, and in full-screen apps |
| Photos | a slideshow from a folder |
| Send to phone | see below |
| Web | your own shortcuts, each opening in a small window |

![The Widgets tab](docs/screenshots/widgets.png)
![More widgets: air quality, countdown, calendar, note, calculator and photos](docs/screenshots/widgets2.png)

**Send to phone:** click the widget and scan the code with your phone's camera. It opens a page served by your own PC over your own Wi-Fi, where you can send photos, files and text to the PC and download what's on the shelf. No app or account needed.

### Desktop

- **Desktop widgets** sit on your wallpaper and stay out of the way of your windows. Drag them anywhere, or lock them.
- **Day clock:** a big time and date, in the size and colour you like.
- **Video wallpaper:** any video plays behind your desktop icons, muted and looping. It pauses while a window covers it or on battery, and is unloaded after two covered minutes.

### Taskbar (optional)

A dock-style taskbar that can replace Windows' own:

- Start, your pinned and open apps, the song, the timer, quick settings and the clock
- **your tray icons with their own menus**, without needing Windows' bar
- live window previews when you hover an app, and icons that grow as the pointer passes
- **Win+1…9** for the apps on the bar
- a bar on every screen, each with that screen's own apps
- it can hide, float or keep its space when a window is maximised

Windows' taskbar comes back as it was when you turn this off or close Notch, even if Notch crashes.

![The Notch taskbar](docs/screenshots/taskbar.png)

### Settings

Click the gear in the island, or the Notch icon next to the clock. Every change applies immediately.

<img src="docs/screenshots/settings.png" alt="The settings window" width="620">

---

## Privacy

Nothing is collected. Only what a feature needs leaves your PC, and only while you use it:

| Feature | What leaves your PC | Where to |
|---|---|---|
| Weather, sun and moon, air quality | the city you typed, and its coordinates | open-meteo.com |
| Synced lyrics (can be turned off) | the song's title, artist, album and length | lrclib.net |
| Prices and price alerts | the symbols you added | Yahoo Finance |
| Exchange rates | the currencies you picked | frankfurter.app |
| Today | a request to your calendar's own link | your calendar provider |
| Websites and Ping | requests to the sites and host you added | those sites |
| Updates (can be turned off) | a request for the latest release | github.com |

- **Clipboard history and its pictures** are encrypted with your Windows account (DPAPI) and stay on the PC.
- **Notifications** are read from Windows' own notification store, read-only.
- **Send to phone** only works on your local network, behind a random code, and stops by itself.

More in [SECURITY.md](SECURITY.md).

## Performance

Measured on a desktop PC with two screens. 10 ms/s is 1 % of a single processor core.

| Situation | Processor | Memory |
|---|---|---|
| Resting, without the taskbar | about 1 ms/s | 16 MB |
| Resting, with the taskbar on both screens | about 1 ms/s | 27 MB |
| Music playing (glow and visualizer moving) | about 7 ms/s | 28 MB |
| The same with the cat awake | about 18 ms/s | 27 MB |
| Resting after heavy use | about 1 ms/s | 35 MB |
| Video wallpaper, playing on a 1440p screen | about 100 ms/s more | 110 MB more |
| Video wallpaper, covered by a window | nothing more | unloaded after two minutes |

The previous version, written in Python, used about 80 MB at rest and 22 ms/s with music playing.

---

## Build it yourself

You need [Rust](https://rustup.rs) with the MSVC toolchain on Windows.

```powershell
git clone https://github.com/DenoFury/notch.git
cd notch
cargo build --release
```

The result is `target\release\notch.exe`. Run it as it is, or rename it to `Notch-Setup.exe`: under that name the same program installs itself.

- `cargo test` runs the tests.
- Set `NOTCH_DATA` to a folder to run a copy with its own settings beside the installed one. Normal data is in `%APPDATA%\Notch`, with errors in `notch.log`.
- `cargo run --example release` makes a signed release. It needs the developer's private key.

```
src/
  main.rs, app.rs, events.rs   start, message loop, and what happens when Windows reports something
  island/                      the island: resting pill, popups, the open card and its tabs
  taskbar/                     the taskbar, its tray and window previews
  services/                    media, audio, clipboard, notifications, weather, updates, phone…
  ui/                          drawing (Direct2D), animation and text fields
  desktop.rs, wallpaper.rs     desktop widgets, day clock, video wallpaper
  settings.rs, install.rs      the settings window, Setup and the uninstaller
```

## License

[MIT](LICENSE): free to use, change and share, including in your own projects.

Built with [windows-rs](https://github.com/microsoft/windows-rs), chrono, serde_json, ed25519-compact and qrcodegen.
