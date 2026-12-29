<p align="center">
  <img src="assets/icons/hicolor/scalable/apps/tetusic.svg" alt="Tetusic Icon" width="148" height="148" />
</p>

<h1 align="center">Tetusic</h1>

<p align="center">
  <strong>App escrita en Rust para descargar, organizar, excluir y sincronizar música.</strong>
</p>

<p align="center">
  <strong>Español</strong> • <a href="README.en.md">English</a>
</p>

<p align="center">
  <a href="#características">Características</a> •
  <a href="#requisitos">Requisitos</a> •
  <a href="#perfiles-de-organización">Perfiles</a> •
  <a href="#instalación">Instalación</a> •
  <a href="#comandos-cli">Comandos CLI</a> •
  <a href="#interfaz-tui">Interfaz TUI</a> •
  <a href="#sincronización-automática-systemd">Systemd Timer</a>
</p>

---

## Características

- **Binario único autónomo:** Compilado en Rust con SQLite embebido, iconos y plantilla `.desktop` integrados dentro del propio ejecutable.
- **Dos modos de ejecución:**
  - **Sin argumentos (`tetusic`):** Abre la **TUI interactiva** con pestañas (`Enlaces`, `Biblioteca`, `Actividad`, `Config`).
  - **Con argumentos (`tetusic --sync`):** Modo **headless** sin interfaz para verificar enlaces, descargar pendientes y eliminar canciones excluidas.
- **Perfiles automáticos (`Album`, `Single`, `Mix`, `Discography`):** Descarga audio en **Opus** con metadatos embebidos y carátula **JPG** siguiendo tu estructura de carpetas. Con **`Discography`** puedes pasar el canal de un artista (ej. `https://music.youtube.com/@kanromusic`) para que obtenga directamente sus lanzamientos oficiales de audio en YouTube Music y organice automáticamente álbumes/EPs en `Albums/` y singles en `Singles/`.
- **Multi-idioma (`system`, `es`, `en`):** Detecta automáticamente el idioma del sistema al iniciar por primera vez (Español o fallback a Inglés para otros idiomas) y permite cambiar entre **Sistema**, **Español** e **Inglés** únicamente desde la propia aplicación (CLI o TUI, sin variables de entorno).
- **Descargas concurrentes (`1` a `3`):** Configurables globalmente en la base de datos o por comando mediante `-j / --concurrency`.
- **Modo IP configurable (`ipv4`, `ipv6`, `auto`):** Por defecto usa **IPv4** (`-4`), pero puede cambiarse a IPv6 (`-6`) o a ambos (`auto`) desde configuración, CLI o TUI.
- **Exclusiones siempre visibles:** Las canciones excluidas permanecen visibles y marcadas (`[✗]`); sus archivos (`.opus` + `cover.*.jpg`) y carpetas vacías se limpian automáticamente al sincronizar (o al instante con `--now` / `x`).
- **Eliminación inteligente de enlaces:** Al borrar un enlace se eliminan sus archivos del disco, conservando intactas las pistas que también pertenezcan a otro enlace activo.
- **Logs persistentes con rotación:** Guardados con rotación automática a 5 MiB (hasta 3 respaldos), consultables desde `tetusic logs` o la pestaña `[3] Actividad`.
- **Integración de escritorio y servicio:** Instala `.desktop` + iconos `hicolor` y un timer de `systemd` (a nivel de usuario o de sistema) con un solo comando.

---

## Requisitos

### 1. Instalar `yt-dlp` con `pip`

Se recomienda instalar la versión oficial más reciente mediante `pip` (asegúrate de tener `~/.local/bin` en tu `$PATH`):

```bash
pip install --user -U yt-dlp
```

*(En distros con entornos Python gestionados externamente —PEP 668— puedes usar `pipx install yt-dlp` o `pip install --user --break-system-packages -U yt-dlp`).*

> **Nota sobre YouTube:** Las versiones recientes de `yt-dlp` recomiendan tener un runtime JavaScript disponible (como `deno` o `node`) para resolver cambios de firma en YouTube.

### 2. Instalar `ffmpeg`

`ffmpeg` es necesario para extraer audio en formato **Opus**, incrustar metadatos y convertir carátulas a **JPG**:

- **Debian / Ubuntu:**
  ```bash
  sudo apt update && sudo apt install -y ffmpeg
  ```
- **Fedora:**
  ```bash
  sudo dnf install -y ffmpeg
  ```
  *(Si no tienes RPM Fusion habilitado, Fedora ofrece `sudo dnf install -y ffmpeg-free`).*
- **openSUSE (Tumbleweed / Leap):**
  ```bash
  sudo zypper install -y ffmpeg
  ```

---

## Perfiles de organización

La carpeta de descargas se guarda en la base de datos SQLite (por defecto `./music` si aún no se ha configurado):

| Perfil | Plantilla de Audio | Plantilla de Carátula (`jpg`) |
| :--- | :--- | :--- |
| **Album** | `%(artist,uploader)s/Albums/%(album)s/%(artist,uploader)s - %(title)s.%(ext)s` | `%(artist,uploader)s/Albums/%(album)s/cover.%(artist,uploader)s - %(title)s.%(ext)s` |
| **Single** | `%(artist,uploader)s/Singles/%(album)s/%(artist,uploader)s - %(title)s.%(ext)s` | `%(artist,uploader)s/Singles/%(album)s/cover.%(artist,uploader)s - %(title)s.%(ext)s` |
| **Mix** | `%(uploader,artist)s/Mixes/%(title)s/%(uploader,artist)s - %(title)s.%(ext)s` | `%(uploader,artist)s/Mixes/%(title)s/cover.%(uploader,artist)s - %(title)s.%(ext)s` |
| **Discography** | Obtiene directamente los lanzamientos oficiales de audio en YouTube Music y clasifica Álbumes/EPs en `Albums/` y Singles en `Singles/` | Usa automáticamente la plantilla de carátula correspondiente (`Albums/` o `Singles/`) |

Todas las descargas utilizan:
```text
-i -f "bestaudio[acodec=opus]/bestaudio" -x --audio-format opus --embed-metadata --write-thumbnail --convert-thumbnails jpg
```

---

## Instalación

### Instalación rápida (binario precompilado — Linux `x86_64` y `aarch64`)

Descarga automáticamente el binario oficial desde **GitHub Releases**, verifica su suma **SHA-256** e instala el ejecutable, los iconos y el archivo `.desktop`:

```bash
curl -fsSL https://raw.githubusercontent.com/exikun00/tetusic/main/install.sh | bash
```

Opciones adicionales del instalador:

```bash
# Instalación global en /usr/local/bin y /usr/local/share
curl -fsSL https://raw.githubusercontent.com/exikun00/tetusic/main/install.sh | sudo bash -s -- --system

# Ideal para servidores headless (sin .desktop ni iconos)
curl -fsSL https://raw.githubusercontent.com/exikun00/tetusic/main/install.sh | sudo bash -s -- --system --no-desktop

# Instalar una versión específica
curl -fsSL https://raw.githubusercontent.com/exikun00/tetusic/main/install.sh | bash -s -- --version v1.0.0
```

### Paquetes `.deb` y `.rpm` (GitHub Releases — `amd64`/`x86_64` y `arm64`/`aarch64`)

Cada versión publicada en **GitHub Releases** incluye paquetes nativos con el binario en `/usr/bin/tetusic`, los iconos `hicolor` y el acceso directo `.desktop`:

- **Debian / Ubuntu / Linux Mint (`.deb`):**
  ```bash
  sudo apt install ./tetusic_*_amd64.deb   # o arm64.deb
  ```
- **Fedora / RHEL / AlmaLinux / Rocky (`.rpm`):**
  ```bash
  sudo dnf install ./tetusic-*.x86_64.rpm  # o aarch64.rpm
  ```
- **openSUSE (`.rpm`):**
  ```bash
  sudo zypper install ./tetusic-*.x86_64.rpm
  ```

### Compilar desde el código fuente

```bash
chmod +x install.sh
./install.sh --from-source            # Compila e instala en ~/.local/bin y ~/.local/share
# o instalación global:
sudo ./install.sh --from-source --system
```

### Generar `.deb` y `.rpm` localmente

```bash
cargo install cargo-deb cargo-generate-rpm
cargo build --release
cargo deb --no-build --no-strip       # Genera target/debian/tetusic_*.deb
cargo generate-rpm                    # Genera target/generate-rpm/tetusic-*.rpm
```

### Solo compilar

```bash
cargo build --release
./target/release/tetusic desktop install
```

### Desinstalar

```bash
curl -fsSL https://raw.githubusercontent.com/exikun00/tetusic/main/install.sh | bash -s -- --uninstall
# o para instalación global:
curl -fsSL https://raw.githubusercontent.com/exikun00/tetusic/main/install.sh | sudo bash -s -- --uninstall --system
```

---

## Comandos CLI

### Flags globales
- `--dir <RUTA>` / `TETUSIC_DIR`: Sobrescribe temporalmente la carpeta de descargas para esa ejecución.
- `--db <RUTA>` / `TETUSIC_DB`: Ruta personalizada al archivo SQLite (por defecto `~/.local/share/tetusic/tetusic.db`).
- `--ip-mode <ipv4|ipv6|auto>` / `TETUSIC_IP_MODE`: Sobrescribe el protocolo IP usado por `yt-dlp` para esa ejecución.
- `-V, --version`: Muestra la versión.

### Sincronización (headless)
```bash
tetusic --sync                     # Sincroniza todos los enlaces activos
tetusic --sync -j 3                # Sincroniza con hasta 3 descargas concurrentes
tetusic --sync --ip-mode auto      # Sincroniza permitiendo IPv4 e IPv6
tetusic --sync --dry-run           # Simula sin descargar ni borrar archivos
tetusic sync 2 -j 2                # Sincroniza únicamente el enlace con ID 2
```

### Agregar y administrar enlaces (validados con `yt-dlp`)
```bash
tetusic album       "<URL>"                       # Atajo rápido para perfil Album
tetusic single      "<URL>" --sync                # Agrega como Single y descarga inmediatamente
tetusic mix         "<URL>" --select --sync -j 2  # Checklist interactivo + descarga concurrente
tetusic discography "https://music.youtube.com/@kanromusic" --select --sync
tetusic add album   "<URL>" --name "Discovery"    # Forma explícita con alias

tetusic list                       # Lista enlaces guardados
tetusic list discography           # Lista solo enlaces de perfil Discography
tetusic remove 2                   # Elimina el enlace #2 y borra sus archivos del disco
```

### Canciones y exclusiones
```bash
tetusic songs                      # Lista todas las canciones (excluidas siempre visibles)
tetusic songs 1 --status excluded  # Filtra canciones excluidas del enlace #1
tetusic songs --search "daft"      # Busca por título, artista, álbum o ID

tetusic exclude <VIDEO_ID>         # Marca excluida (se borra en el próximo --sync)
tetusic exclude <VIDEO_ID> --now   # Marca excluida y borra archivos al instante
tetusic include <VIDEO_ID>         # Quita la exclusión
```

### Configuración, logs y diagnóstico
```bash
tetusic config show                # Muestra ajustes actuales
tetusic config dir ~/Music         # Guarda la ruta de descargas en la base de datos
tetusic config concurrency 2       # Cambia concurrencia por defecto (1 a 3)
tetusic config ip-mode auto        # Cambia modo IP por defecto (ipv4, ipv6, auto)
tetusic config language es         # Cambia idioma de la app (system, es, en)
tetusic config clean-empty-dirs true

tetusic logs -n 50                 # Últimas 50 entradas del log persistente
tetusic logs --errors              # Solo advertencias y errores
tetusic check                      # Verifica yt-dlp, ffmpeg, BD, modo IP, logs y timer
```

---

## Modo IP (`ipv4` / `ipv6` / `auto`)

Algunos proveedores de Internet presentan bloqueos o lentitud en IPv6 al conectar con YouTube, por lo que Tetusic usa **`ipv4` (`-4`) por defecto**. Puedes cambiar este comportamiento en cualquier momento:

| Modo | Bandera en `yt-dlp` | Cuándo usarlo |
| :--- | :--- | :--- |
| **`ipv4`** *(por defecto)* | `-4` | Redes con problemas o timeouts en IPv6. |
| **`ipv6`** | `-6` | Redes exclusivas o preferentes en IPv6. |
| **`auto`** | *(ninguna — ambos)* | Deja que el sistema y `yt-dlp` negocien IPv4/IPv6 automáticamente. |

```bash
# Persistente en la base de datos:
tetusic config ip-mode ipv4
tetusic config ip-mode ipv6
tetusic config ip-mode auto

# Temporal en cualquier comando o al abrir la TUI:
tetusic --sync --ip-mode auto
tetusic discography "https://music.youtube.com/@kanromusic" --ip-mode ipv6
```

También puedes cambiarlo directamente desde la pestaña **`[4] Config`** dentro de la TUI.

---

## Multi-idioma (`system` / `es` / `en`)

Tetusic incluye interfaz y mensajes en **Español** e **Inglés**. Al ejecutarse por primera vez utiliza el modo **`system`**, que detecta el idioma del sistema operativo (si es español muestra Español; para cualquier otro idioma usa Inglés como respaldo).

El idioma **solo se configura desde dentro del programa** (no acepta variables de entorno):

```bash
tetusic config language system   # Detecta el idioma del sistema (fallback a inglés)
tetusic config language es       # Fuerza Español
tetusic config language en       # Fuerza Inglés
```

En la TUI también puedes cambiarlo en vivo desde **`[4] Config`** → **Idioma** sin reiniciar la aplicación.

---

## Sincronización automática (`systemd`)

Tetusic puede instalar un timer de `systemd` con `Persistent=true` tanto **a nivel de usuario** como **a nivel de sistema** (ideal para servidores sin sesión activa).

> **Recomendación en servidores:** Configura primero una ruta absoluta de descargas (`tetusic config dir /ruta/absoluta/music`) para que el servicio no dependa del directorio actual.

### A nivel de usuario (`~/.config/systemd/user/`)

```bash
tetusic service install --at 03:00         # Sincroniza todos los días a las 03:00
tetusic service install --at 03:00 -j 2    # Con 2 descargas concurrentes
tetusic service status                     # Estado y próxima ejecución
tetusic service uninstall                  # Desactiva y elimina las unidades
```

Si lo usas en un servidor sin sesión gráfica/SSH abierta, habilita *linger* para que el timer de usuario se ejecute tras reiniciar:
```bash
sudo loginctl enable-linger "$USER"
```

Consultar logs del servicio de usuario:
```bash
journalctl --user -u tetusic.service
```

### A nivel de sistema (`/etc/systemd/system/`)

Ideal para servidores o NAS donde el servicio debe arrancar siempre con el sistema:

```bash
# Instala las unidades en /etc/systemd/system/ (ejecuta como $SUDO_USER por defecto)
sudo tetusic service install --system --at 03:00 -j 2

# O especifica explícitamente el usuario Linux (y opcionalmente una base de datos concreta)
sudo tetusic service install --system --at 03:00 -j 2 --user miusuario
sudo tetusic service install --system --at 03:00 --user miusuario --db /var/lib/tetusic/tetusic.db

# Consultar estado o desinstalar
tetusic service status --system
sudo tetusic service uninstall --system
```

Al instalar con `--system`, Tetusic configura automáticamente `User=`, `WorkingDirectory=`, `TETUSIC_DB` (apuntando a la base de datos del usuario destino salvo que pases `--db`) e incluye `~/.local/bin` en `PATH` para encontrar `yt-dlp`. Si vas a usar un usuario distinto con `--user`, instala el binario globalmente primero (`sudo ./install.sh --system`).

Consultar logs del servicio de sistema:
```bash
journalctl -u tetusic.service
```

### ¿Qué base de datos usa el servicio?

Al instalar el servicio a nivel de sistema, Tetusic deja fijada la ruta de la base de datos en `/etc/systemd/system/tetusic.service` mediante `Environment="TETUSIC_DB=..."`:

| Cómo lo instalaste | Usuario (`User=`) | Base de datos que consulta el servicio |
| :--- | :--- | :--- |
| `sudo tetusic service install --system --at 03:00` | Tu usuario (`$SUDO_USER`) | `/home/<tu_usuario>/.local/share/tetusic/tetusic.db` |
| `sudo tetusic service install --system --at 03:00 --user media` | `media` | `/home/media/.local/share/tetusic/tetusic.db` |
| `tetusic service install --system --at 03:00` *(como `root`)* | `root` | `/root/.local/share/tetusic/tetusic.db` |
| Cualquiera de los anteriores con `--db /ruta/custom.db` | Según el caso | `/ruta/custom.db` |

- **Mismo usuario:** si el usuario **A** instaló el servicio con `sudo` (sin cambiar `--user` ni `--db`), cualquier cambio que **A** haga después al abrir `tetusic` (agregar enlaces, excluir canciones, cambiar carpeta o modo IP) se guarda en esa misma base de datos y el servicio lo usará automáticamente en la siguiente sincronización, sin reiniciar ni reinstalar nada.
- **Otro usuario:** si otro usuario **B** ejecuta `tetusic`, modificará su propia base de datos (`/home/B/.local/share/tetusic/tetusic.db`), por lo que el servicio instalado por **A** solo verá los cambios de **A**. Para compartir la misma biblioteca entre varios usuarios o un usuario dedicado, instala el servicio con `--db /ruta/compartida/tetusic.db` y abre `tetusic --db /ruta/compartida/tetusic.db`.

---

## Interfaz TUI

Ejecuta `tetusic` sin argumentos para abrir la TUI combinada:

- **`[1] Enlaces`:** Enlaces a la izquierda, canciones del enlace + inspector de detalle a la derecha.
- **`[2] Biblioteca`:** Tabla global a ancho completo con búsqueda en vivo (`/`), filtro por estado (`f`) y perfil (`t`).
- **`[3] Actividad`:** Barra de progreso en vivo, tarjetas de workers concurrentes (`1..3`) y visor de logs coloreado.
- **`[4] Config`:** Edición directa de carpeta de descargas, concurrencia, modo IP (`ipv4`/`ipv6`/`auto`), idioma (`system`/`es`/`en`), timer de `systemd` e integración `.desktop`.

### Atajos principales
| Tecla | Acción |
| :--- | :--- |
| `1` `2` `3` `4` | Cambiar de pestaña |
| `Tab` / `←` `→` | Alternar panel Enlaces ↔ Canciones en `[1]` |
| `a` | Agregar nuevo enlace (valida con `yt-dlp` y abre checklist) |
| `Space` | Excluir o incluir la canción seleccionada |
| `x` | Excluir y borrar del disco inmediatamente |
| `s` / `S` | Sincronizar todos los enlaces / solo el enlace seleccionado |
| `d` | Eliminar enlace seleccionado (con vista previa y confirmación) |
| `/` `t` `f` | Buscar / Filtrar por perfil / Filtrar por estado |
| `?` / `q` | Ayuda completa / Salir |

---

## Créditos y Licencia

- **Autor:** [Exikun00](https://github.com/exikun00/tetusic)
- **Créditos del logo:** Imagen base creada por [chio_ri](https://piapro.jp/chio_ri).
- **Licencia:** Distribuido bajo la licencia **GNU GPL v3.0 o posterior (`GPL-3.0-or-later`)**. Consulta el archivo [LICENSE](LICENSE) para más detalles.
