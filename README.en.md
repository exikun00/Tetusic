<p align="center">
  <img src="assets/icons/hicolor/scalable/apps/tetusic.svg" alt="Tetusic Icon" width="148" height="148" />
</p>

<h1 align="center">Tetusic</h1>

<p align="center">
  <strong>Rust application to download, organize, exclude, and sync music.</strong>
</p>

<p align="center">
  <a href="README.md">Español</a> • <strong>English</strong>
</p>

<p align="center">
  <a href="#features">Features</a> •
  <a href="#requirements">Requirements</a> •
  <a href="#organization-profiles">Profiles</a> •
  <a href="#installation">Installation</a> •
  <a href="#cli-commands">CLI Commands</a> •
  <a href="#tui-interface">TUI Interface</a> •
  <a href="#scheduled-sync-systemd">Systemd Timer</a>
</p>

---

## Features

- **Single self-contained binary:** Compiled in Rust with embedded SQLite, icons, and `.desktop` template bundled right inside the executable.
- **Two execution modes:**
  - **No arguments (`tetusic`):** Launches the interactive **TUI** with tabs (`Enlaces`, `Biblioteca`, `Actividad`, `Config`).
  - **With arguments (`tetusic --sync`):** **Headless** mode with no UI to verify links, download missing tracks, and delete excluded files.
- **Automatic profiles (`Album`, `Single`, `Mix`, `Discography`):** Downloads **Opus** audio with embedded metadata and **JPG** covers following a consistent folder layout. With **`Discography`**, pass an artist channel URL (e.g. `https://music.youtube.com/@kanromusic`) to fetch official audio-only YouTube Music releases and automatically organize albums/EPs under `Albums/` and singles under `Singles/`.
- **Multi-language (`system`, `es`, `en`):** Automatically detects your OS language on first run (Spanish or English fallback for any other locale), and lets you switch between **System**, **Spanish**, and **English** strictly from inside the app (CLI or TUI, no environment variables).
- **Concurrent downloads (`1` to `3`):** Persisted in SQLite or overridden per command with `-j / --concurrency`.
- **Configurable IP mode (`ipv4`, `ipv6`, `auto`):** Defaults to **IPv4** (`-4`), configurable to IPv6 (`-6`) or both (`auto`) via config, CLI flags, or TUI.
- **Excluded tracks always visible:** Excluded songs remain visibly marked (`[✗]`); their local files (`.opus` + `cover.*.jpg`) and empty parent folders are cleaned up automatically on sync (or immediately via `--now` / `x`).
- **Smart link deletion:** Removing a link deletes its downloaded files from disk while keeping tracks shared with other active links intact.
- **Persistent rotating logs:** Stored with automatic 5 MiB rotation (up to 3 backups), viewable via `tetusic logs` or the `[3] Actividad` tab.
- **Desktop & service integration:** Install `.desktop` + `hicolor` icons and a `systemd` timer (user-level or system-wide) in a single command.

---

## Requirements

### 1. Install `yt-dlp` with `pip`

Installing the latest upstream release via `pip` is recommended (make sure `~/.local/bin` is in your `$PATH`):

```bash
pip install --user -U yt-dlp
```

*(On distros with externally managed Python environments —PEP 668— you can use `pipx install yt-dlp` or `pip install --user --break-system-packages -U yt-dlp`).*

> **YouTube note:** Recent `yt-dlp` releases recommend having a JavaScript runtime available (such as `deno` or `node`) to handle YouTube player signature extraction.

### 2. Install `ffmpeg`

`ffmpeg` is required to extract **Opus** audio, embed metadata, and convert thumbnails to **JPG**:

- **Debian / Ubuntu:**
  ```bash
  sudo apt update && sudo apt install -y ffmpeg
  ```
- **Fedora:**
  ```bash
  sudo dnf install -y ffmpeg
  ```
  *(If RPM Fusion is not enabled, Fedora provides `sudo dnf install -y ffmpeg-free`).*
- **openSUSE (Tumbleweed / Leap):**
  ```bash
  sudo zypper install -y ffmpeg
  ```

---

## Organization profiles

The target music directory is stored in SQLite (defaults to `./music` when unset):

| Profile | Audio Template | Cover Template (`jpg`) |
| :--- | :--- | :--- |
| **Album** | `%(artist,uploader)s/Albums/%(album)s/%(artist,uploader)s - %(title)s.%(ext)s` | `%(artist,uploader)s/Albums/%(album)s/cover.%(artist,uploader)s - %(title)s.%(ext)s` |
| **Single** | `%(artist,uploader)s/Singles/%(album)s/%(artist,uploader)s - %(title)s.%(ext)s` | `%(artist,uploader)s/Singles/%(album)s/cover.%(artist,uploader)s - %(title)s.%(ext)s` |
| **Mix** | `%(uploader,artist)s/Mixes/%(title)s/%(uploader,artist)s - %(title)s.%(ext)s` | `%(uploader,artist)s/Mixes/%(title)s/cover.%(uploader,artist)s - %(title)s.%(ext)s` |
| **Discography** | Fetches official audio-only YouTube Music releases and classifies Albums/EPs into `Albums/` and Singles into `Singles/` | Automatically uses the matching cover template (`Albums/` or `Singles/`) |

All downloads use:
```text
-i -f "bestaudio[acodec=opus]/bestaudio" -x --audio-format opus --embed-metadata --write-thumbnail --convert-thumbnails jpg
```

---

## Installation

### Quick install (prebuilt binary — Linux `x86_64` and `aarch64`)

Automatically downloads the official binary from **GitHub Releases**, verifies its **SHA-256** checksum, and installs the executable, icons, and `.desktop` entry:

```bash
curl -fsSL https://raw.githubusercontent.com/exikun00/tetusic/main/install.sh | bash
```

Additional installer options:

```bash
# System-wide install to /usr/local/bin and /usr/local/share
curl -fsSL https://raw.githubusercontent.com/exikun00/tetusic/main/install.sh | sudo bash -s -- --system

# Headless server install (skip .desktop and icons)
curl -fsSL https://raw.githubusercontent.com/exikun00/tetusic/main/install.sh | sudo bash -s -- --system --no-desktop

# Install a specific release tag
curl -fsSL https://raw.githubusercontent.com/exikun00/tetusic/main/install.sh | bash -s -- --version v1.0.0
```

### `.deb` and `.rpm` packages (GitHub Releases — `amd64`/`x86_64` and `arm64`/`aarch64`)

Every release published on **GitHub Releases** includes native packages bundling `/usr/bin/tetusic`, the `hicolor` icons, and the `.desktop` entry:

- **Debian / Ubuntu / Linux Mint (`.deb`):**
  ```bash
  sudo apt install ./tetusic_*_amd64.deb   # or arm64.deb
  ```
- **Fedora / RHEL / AlmaLinux / Rocky (`.rpm`):**
  ```bash
  sudo dnf install ./tetusic-*.x86_64.rpm  # or aarch64.rpm
  ```
- **openSUSE (`.rpm`):**
  ```bash
  sudo zypper install ./tetusic-*.x86_64.rpm
  ```

### Build from source

```bash
chmod +x install.sh
./install.sh --from-source            # Builds and installs to ~/.local/bin and ~/.local/share
# or system-wide:
sudo ./install.sh --from-source --system
```

### Build `.deb` and `.rpm` locally

```bash
cargo install cargo-deb cargo-generate-rpm
cargo build --release
cargo deb --no-build --no-strip       # Generates target/debian/tetusic_*.deb
cargo generate-rpm                    # Generates target/generate-rpm/tetusic-*.rpm
```

### Build only

```bash
cargo build --release
./target/release/tetusic desktop install
```

### Uninstall

```bash
curl -fsSL https://raw.githubusercontent.com/exikun00/tetusic/main/install.sh | bash -s -- --uninstall
# or for a system-wide installation:
curl -fsSL https://raw.githubusercontent.com/exikun00/tetusic/main/install.sh | sudo bash -s -- --uninstall --system
```

---

## CLI commands

### Global flags
- `--dir <PATH>` / `TETUSIC_DIR`: Temporarily overrides the download directory for that run.
- `--db <PATH>` / `TETUSIC_DB`: Custom SQLite database path (default: `~/.local/share/tetusic/tetusic.db`).
- `--ip-mode <ipv4|ipv6|auto>` / `TETUSIC_IP_MODE`: Overrides the IP protocol used by `yt-dlp` for that run.
- `-V, --version`: Prints version information.

### Sync (headless)
```bash
tetusic --sync                     # Sync all enabled links
tetusic --sync -j 3                # Sync with up to 3 concurrent downloads
tetusic --sync --ip-mode auto      # Sync allowing both IPv4 and IPv6
tetusic --sync --dry-run           # Simulate without downloading or deleting files
tetusic sync 2 -j 2                # Sync only link ID 2
```

### Add and manage links (validated with `yt-dlp`)
```bash
tetusic album       "<URL>"                       # Quick shortcut for Album profile
tetusic single      "<URL>" --sync                # Add as Single and download immediately
tetusic mix         "<URL>" --select --sync -j 2  # Interactive checklist + concurrent download
tetusic discography "https://music.youtube.com/@kanromusic" --select --sync
tetusic add album   "<URL>" --name "Discovery"    # Explicit form with custom alias

tetusic list                       # List saved links
tetusic list discography           # Filter links by Discography profile
tetusic remove 2                   # Delete link #2 and remove its files from disk
```

### Songs and exclusions
```bash
tetusic songs                      # List all songs (excluded tracks always shown)
tetusic songs 1 --status excluded  # Filter excluded tracks in link #1
tetusic songs --search "daft"      # Search by title, artist, album, or video ID

tetusic exclude <VIDEO_ID>         # Mark excluded (deleted on next --sync)
tetusic exclude <VIDEO_ID> --now   # Mark excluded and delete files immediately
tetusic include <VIDEO_ID>         # Remove exclusion
```

### Configuration, logs, and diagnostics
```bash
tetusic config show                # Show current settings
tetusic config dir ~/Music         # Persist download directory in SQLite
tetusic config concurrency 2       # Set default concurrency (1 to 3)
tetusic config ip-mode auto        # Set default IP mode (ipv4, ipv6, auto)
tetusic config language en         # Set app language (system, es, en)
tetusic config clean-empty-dirs true

tetusic logs -n 50                 # Last 50 persistent log entries
tetusic logs --errors              # Warnings and errors only
tetusic check                      # Verify yt-dlp, ffmpeg, DB, IP mode, logs, and timer
```

---

## IP mode (`ipv4` / `ipv6` / `auto`)

Some ISPs experience IPv6 stalls or timeouts against YouTube, so Tetusic defaults to **`ipv4` (`-4`)**. You can switch modes at any time:

| Mode | `yt-dlp` Flag | When to use |
| :--- | :--- | :--- |
| **`ipv4`** *(default)* | `-4` | Networks with broken or slow IPv6 routing. |
| **`ipv6`** | `-6` | IPv6-only or IPv6-preferred networks. |
| **`auto`** | *(none — both)* | Let the OS and `yt-dlp` negotiate IPv4/IPv6 automatically. |

```bash
# Persisted in SQLite:
tetusic config ip-mode ipv4
tetusic config ip-mode ipv6
tetusic config ip-mode auto

# Temporary override on any command or TUI launch:
tetusic --sync --ip-mode auto
tetusic discography "https://music.youtube.com/@kanromusic" --ip-mode ipv6
```

You can also toggle it directly inside the **`[4] Config`** tab in the TUI.

---

## Multi-language (`system` / `es` / `en`)

Tetusic ships with full **Spanish** and **English** support. On first run it defaults to **`system`**, automatically matching your OS locale (Spanish for `es*` locales, falling back to English for all other languages).

The language can **only be changed from inside the program** (environment variable overrides are intentionally not supported):

```bash
tetusic config language system   # Match OS locale (English fallback)
tetusic config language es       # Force Spanish
tetusic config language en       # Force English
```

Inside the TUI you can also switch languages live from **`[4] Config`** → **Language** without restarting.

---

## Scheduled sync (`systemd`)

Tetusic can install a `systemd` timer (`Persistent=true`) either **per-user** or **system-wide** (ideal for headless servers).

> **Server tip:** Set an absolute music directory first (`tetusic config dir /absolute/path/to/music`) so the service never depends on the current working directory.

### User-level (`~/.config/systemd/user/`)

```bash
tetusic service install --at 03:00         # Daily sync at 03:00
tetusic service install --at 03:00 -j 2    # With 2 concurrent downloads
tetusic service status                     # Timer status and next scheduled run
tetusic service uninstall                  # Disable and remove user units
```

On headless servers without an active login session, enable lingering so user timers run after reboot:
```bash
sudo loginctl enable-linger "$USER"
```

Inspect user service logs:
```bash
journalctl --user -u tetusic.service
```

### System-wide (`/etc/systemd/system/`)

Recommended for servers or NAS setups where the timer must always run at boot:

```bash
# Install units into /etc/systemd/system/ (runs as $SUDO_USER by default)
sudo tetusic service install --system --at 03:00 -j 2

# Or explicitly choose the Linux user (and optionally a custom database path)
sudo tetusic service install --system --at 03:00 -j 2 --user myuser
sudo tetusic service install --system --at 03:00 --user myuser --db /var/lib/tetusic/tetusic.db

# Check status or uninstall
tetusic service status --system
sudo tetusic service uninstall --system
```

When installing with `--system`, Tetusic automatically configures `User=`, `WorkingDirectory=`, `TETUSIC_DB` (pointing to the target user's database unless `--db` is given), and includes `~/.local/bin` in `PATH` so pip-installed `yt-dlp` is found. When using a different `--user`, install the binary globally first (`sudo ./install.sh --system`).

Inspect system service logs:
```bash
journalctl -u tetusic.service
```

### Which database does the service use?

When installing the system-wide service, Tetusic pins the database path inside `/etc/systemd/system/tetusic.service` via `Environment="TETUSIC_DB=..."`:

| How you installed it | Linux user (`User=`) | Database read by the service |
| :--- | :--- | :--- |
| `sudo tetusic service install --system --at 03:00` | Your user (`$SUDO_USER`) | `/home/<your_user>/.local/share/tetusic/tetusic.db` |
| `sudo tetusic service install --system --at 03:00 --user media` | `media` | `/home/media/.local/share/tetusic/tetusic.db` |
| `tetusic service install --system --at 03:00` *(as `root`)* | `root` | `/root/.local/share/tetusic/tetusic.db` |
| Any of the above with `--db /path/custom.db` | As above | `/path/custom.db` |

- **Same user:** if user **A** installed the service with `sudo` (without changing `--user` or `--db`), any changes **A** later makes in `tetusic` (adding links, excluding tracks, changing the music folder or IP mode) are saved to that same database and picked up automatically on the next sync — no service restart or reinstall needed.
- **Another user:** if another user **B** runs `tetusic`, they edit their own database (`/home/B/.local/share/tetusic/tetusic.db`), so the service installed by **A** only sees **A**'s changes. To share one library across users or with a dedicated service account, install with `--db /shared/path/tetusic.db` and launch `tetusic --db /shared/path/tetusic.db`.

---

## TUI interface

Run `tetusic` without arguments to launch the combined TUI:

- **`[1] Enlaces`:** Master-detail view with links on the left and selected link tracks + inspector on the right.
- **`[2] Biblioteca`:** Full-width global library table with live search (`/`), status filter (`f`), and profile filter (`t`).
- **`[3] Actividad`:** Live progress bar, concurrent worker slots (`1..3`), and colorized log viewer.
- **`[4] Config`:** In-place editing for music folder, concurrency, IP mode (`ipv4`/`ipv6`/`auto`), language (`system`/`es`/`en`), `systemd` timer, and `.desktop` integration.

### Main keybindings
| Key | Action |
| :--- | :--- |
| `1` `2` `3` `4` | Switch tabs |
| `Tab` / `←` `→` | Switch Links ↔ Songs focus in `[1]` |
| `a` | Add a new link (validates with `yt-dlp` and opens checklist) |
| `Space` | Exclude or re-include the selected track |
| `x` | Exclude and delete local files immediately |
| `s` / `S` | Sync all links / sync selected link only |
| `d` | Delete selected link (with file preview and confirmation) |
| `/` `t` `f` | Search / Filter by profile / Filter by status |
| `?` / `q` | Full help modal / Quit |

---

## Credits & License

- **Author:** [Exikun00](https://github.com/exikun00/tetusic)
- **Logo credits:** Base artwork created by [chio_ri](https://piapro.jp/chio_ri).
- **License:** Distributed under the **GNU General Public License v3.0 or later (`GPL-3.0-or-later`)**. See [LICENSE](LICENSE) for details.
