# Installing Slipstream

Slipstream installs **alongside** the desktop you use now. Nothing about your current setup changes: you pick Slipstream from the list at the login screen, and you can go back at any time.

[← back to the README](../README.md)

## What you need

- Linux with **logind** (systemd-logind or elogind) or **seatd**, and a GPU whose driver supports GBM and EGL. Mesa (Intel, AMD) is what it's tested on.
- A display manager that lists Wayland sessions: Plasma Login, SDDM, GDM, LightDM, greetd or ly. Without one, start it from a text console with `slipstream --session`. If your system logs in automatically, the installer says how to reach the session list.
- [The libraries listed below](#the-libraries-it-needs), at those versions or newer. Debian 13, Ubuntu 26.04 and Fedora 43 have them all. The download carries its own copy of anything that changes too often to rely on, so one build runs on every current distribution.
- Recommended, each for one feature: Xwayland, xdg-desktop-portal 1.17+ (dark apps, file dialogs, app shortcuts, apps keeping the screen awake), xdg-desktop-portal-wlr 0.8+ (screen sharing), WirePlumber and PipeWire tools (volume), NetworkManager (Wi-Fi), BlueZ (Bluetooth), power-profiles-daemon, bubblewrap 0.10+ (plugins). The packages recommend them (Arch lists them as optional), and the one command offers to install whichever are missing.

## Installing

### From your package manager

On these distributions, Slipstream comes as a package called `slipstream-desktop`, from repositories we look after ourselves. Your package manager installs it and keeps it up to date with everything else:

| Distribution | How |
|---|---|
| Arch | [Add our repository](#arch), then `sudo pacman -Syu slipstream-desktop` |
| Debian 13 | [Add our repository](#debian-13-and-ubuntu-2604), then `sudo apt install slipstream-desktop` |
| Fedora 43 and 44 | `sudo dnf config-manager addrepo --from-repofile=https://download.opensuse.org/repositories/home:peterwalker78/Fedora_$(rpm -E %fedora)/home:peterwalker78.repo`, then `sudo dnf install slipstream-desktop` |
| openSUSE Tumbleweed | `sudo zypper addrepo https://download.opensuse.org/repositories/home:peterwalker78/openSUSE_Tumbleweed/home:peterwalker78.repo`, then `sudo zypper install slipstream-desktop` |
| Ubuntu 26.04 | [Add our repository](#debian-13-and-ubuntu-2604), then `sudo apt install slipstream-desktop` |

Then log out and choose **Slipstream** on the login screen.

The package is Slipstream alone. Glimmerwood, a browser, and Westering, a few quiet minutes under the night sky, go well with it; get them from [Glimmerwood's page](https://github.com/peterwalker78/glimmerwood) and [Westering's](https://github.com/peterwalker78/westering) if you'd like them.

#### Debian 13 and Ubuntu 26.04

Our repository is on the openSUSE Build Service, which builds the package for both. On Debian 13:

```sh
curl -fsSL https://download.opensuse.org/repositories/home:/peterwalker78/Debian_13/Release.key | sudo tee /etc/apt/keyrings/slipstream.asc >/dev/null
echo "deb [signed-by=/etc/apt/keyrings/slipstream.asc] https://download.opensuse.org/repositories/home:/peterwalker78/Debian_13/ /" | sudo tee /etc/apt/sources.list.d/slipstream.list
sudo apt update && sudo apt install slipstream-desktop
```

On Ubuntu 26.04, the same three lines with `xUbuntu_26.04` in place of `Debian_13`.

#### Arch

The same repository builds it for Arch. Trust its signing key, add it to `/etc/pacman.conf`, then install:

```sh
curl -fsSL https://download.opensuse.org/repositories/home:/peterwalker78/Arch/x86_64/home_peterwalker78_Arch.key | sudo pacman-key --add -
sudo pacman-key --lsign-key "$(curl -fsSL https://download.opensuse.org/repositories/home:/peterwalker78/Arch/x86_64/home_peterwalker78_Arch.key | gpg --with-colons --import-options show-only --import | awk -F: '/^fpr/ { print $10; exit }')"
printf '\n[home_peterwalker78_Arch]\nServer = https://download.opensuse.org/repositories/home:/peterwalker78/Arch/$arch\n' | sudo tee -a /etc/pacman.conf
sudo pacman -Syu slipstream-desktop
```

### Everywhere else

On any other distribution, and on atomic ones such as Bazzite, Silverblue and Kinoite, whose `/usr` a package can't change without rebuilding the system image, it's one command. It downloads the newest release, checks its published checksum and signature, and runs the installer, which says what it will do before writing anything:

```sh
sh -c "$(curl -fsSL https://raw.githubusercontent.com/peterwalker78/slipstream-desktop/main/install.sh)"
```

Then log out and choose **Slipstream** on the login screen. Super+K shows every key.

To look before you leap, put an option after `--`. `--try` opens Slipstream in a window on the desktop you're using now; `--check` says what installing would do and installs nothing:

```sh
sh -c "$(curl -fsSL https://raw.githubusercontent.com/peterwalker78/slipstream-desktop/main/install.sh)" -- --try
```

The other options go the same way: `--version v0.6.0` installs that release instead of the newest, `--dir DIR` unpacks the download there instead of `~/.cache/slipstream-install`, and `--yes` takes every step the installer offers without asking.

Prefer to read what you run? [`install.sh`](../install.sh) is a short shell script that does nothing clever, and the [releases page](https://github.com/peterwalker78/slipstream-desktop/releases) has the same download to unpack yourself:

```sh
sha256sum -c slipstream-*-linux-x86_64.tar.gz.sha256
tar xf slipstream-*-linux-x86_64.tar.gz
cd slipstream-*-linux-x86_64
scripts/try-slipstream             # optional: run it in a window first
scripts/install-session --check    # what it would do, and what's missing; writes nothing
scripts/install-session            # installs it; asks for your password once
```

Every download is built by GitHub from a tagged commit, and comes with a signed record of where it was built. With the GitHub CLI: `gh attestation verify slipstream-*.tar.gz --repo peterwalker78/slipstream-desktop`.

## Which distributions it runs on

| | |
|---|---|
| **Used daily** | Bazzite (Fedora Atomic), on real hardware. Where the rough edges are found. |
| **Checked on every release** | Debian 13, Ubuntu 26.04, Fedora 43 and 44, Arch and openSUSE Tumbleweed: each one installs the download, and builds and installs the package, in a container and starts it. Repeated weekly against Debian testing, Ubuntu rolling, Fedora Rawhide, Arch and Tumbleweed, so a change in a distribution shows up here first. |
| **Should work** | Any distribution with [the libraries it needs](#the-libraries-it-needs), and logind or seatd: Linux Mint 23, Pop!_OS 26.04, Manjaro, EndeavourOS, CachyOS, Nobara, Omarchy, Aurora, Bluefin, Silverblue, Kinoite. Please report it if it doesn't. |
| **Not yet** | Ubuntu 24.04 and what's built on it (Linux Mint 22, Pop!_OS 24.04, Zorin 18): the Settings app needs Pango 1.56, and they have 1.52. Debian 12 and the RHEL family, which are older still. Alpine and other musl systems, NixOS and Guix, which all need a build of their own. Systems with neither logind nor seatd. ARM machines. |

Screen sharing needs xdg-desktop-portal-wlr 0.8 or newer, which is where the capture protocols Slipstream speaks arrived. Debian 13 and Ubuntu 25.10 package 0.7, so sharing doesn't work there yet; everything else does, and the installer says so plainly.

## What the installer does

This is the one command's installer. A package puts the same files under `/usr` instead, and your package manager updates and removes it.

- **The programs go in `/usr/local/bin`**, so everyone with an account on the machine can use Slipstream, along with the Settings app's entry, the session's systemd units and the portal settings.
- **A copy in your own `~/.local/bin` comes first**, so a build of your own runs for you and the installed release for everyone else.
- **It checks first, and writes all or nothing.** Its system files are staged and moved into place together, so a failure part way changes nothing. A refusal writes nothing at all.
- **It leaves other files alone**, and never replaces or removes a file it didn't write.
- **Packages are your call.** It names what's missing and offers to install it with your own package manager; on atomic systems, where that rewrites the system image, it prints the command instead of running it. Without a terminal it asks nothing and installs nothing.
- **It asks before adding the extras that come with it,** the apps Glimmerwood and Westering, and agent-notify, a plugin for anyone who runs an AI coding agent in a terminal, one at a time. A no is remembered.
- **`--uninstall`** removes exactly what it wrote, keeping your settings unless you add `--purge`.

## Building it yourself

On Ubuntu 26.04, install the build tools and libraries, then build and install from your clone:

```sh
sudo apt install git build-essential clang mold pkg-config rustup libxkbcommon-dev libwayland-dev \
    libsystemd-dev libudev-dev libinput-dev libgbm-dev libseat-dev libdrm-dev libegl-dev \
    libpixman-1-dev libdisplay-info-dev libgtk-4-dev
git clone https://github.com/peterwalker78/slipstream-desktop.git
cd slipstream-desktop
scripts/update-session     # builds (rustup fetches the Rust version Slipstream needs) and installs
scripts/install-session    # once
```

On an atomic system (Bazzite, Silverblue, Kinoite), build in a Fedora 44 distrobox called `slipstream`, which `update-session` uses when it's there:

```sh
distrobox create --name slipstream --image registry.fedoraproject.org/fedora-toolbox:44
distrobox enter slipstream -- sudo dnf install -y gcc clang mold rustup pkgconf-pkg-config \
    libxkbcommon-devel wayland-devel systemd-devel libinput-devel mesa-libgbm-devel \
    libseat-devel libdrm-devel mesa-libEGL-devel pixman-devel libdisplay-info-devel gtk4-devel
distrobox enter slipstream -- rustup-init -y
```

Then, from the host, in your clone:

```sh
scripts/update-session     # builds in the box (or with the cargo on your system) and installs
scripts/install-session    # once
```

Packaging it, or curious how the downloads are built? `scripts/build-portable` is what CI runs: it builds libdisplay-info and links it in, and `scripts/check-portable` then proves the result asks for nothing newer than glibc 2.39 and links nothing unusual. A distribution package needs none of that: a plain `cargo build --release --locked` against the system's own libraries is the right thing. [`packaging/`](../packaging) has the RPM spec, the Debian packaging and the PKGBUILD our own packages are built from, and every release carries `slipstream-desktop-VERSION.tar.xz`, the source with every crate it needs, for build services that work offline. It needs Rust 1.92 or newer; on Debian 13 that's the `rustc-web` package.

### The libraries it needs

The compositor, `slipstream`, links:

- glibc 2.39 or newer, and libgcc_s
- libinput 1.19 or newer
- libxkbcommon 0.5 or newer
- libudev, from systemd or eudev
- libseat, from seatd, which talks to logind or seatd itself
- libgbm, from a Mesa recent enough to have `gbm_bo_create_with_modifiers2`

It loads these while it runs:

- libEGL.so.1, from Mesa or glvnd
- libpam.so.0, for the lock screen
- `Xwayland`, only for X11 apps

The Settings app, `slipstream-settings`, links GTK 4.14 or newer and Pango 1.56 or newer, with the cairo and GLib that GTK brings.

libdisplay-info is linked in, because its soname changes with every release. Without a systemd user manager, everything still works; apps just don't each get a scope of their own.

## Updating

A package updates with the rest of your system.

Otherwise, run the install command again: it fetches the newest release and installs it over the old one, which is safe to do at any time. From a clone, `scripts/update-session` builds and installs your own copy instead. Either way, the new version starts at your next login, and your settings carry over as they are: a new release reads the settings file of the one before, and only adds to it.

Slipstream never checks for updates by itself, and nothing here contacts the internet unless you ask it to.

## Uninstalling

A package comes off like any other: `sudo apt remove slipstream-desktop`, `sudo dnf remove slipstream-desktop`, `sudo pacman -R slipstream-desktop` or `sudo zypper remove slipstream-desktop`.

Otherwise, from another desktop, the same one command with `--uninstall`:

```sh
sh -c "$(curl -fsSL https://raw.githubusercontent.com/peterwalker78/slipstream-desktop/main/install.sh)" -- --uninstall
```

It removes the session, the programs, their units and portal settings, exactly as the installer listed them. Add `--purge` for your Slipstream settings, log and saved layout too. From an unpacked download or a clone, `scripts/install-session --uninstall` does the same.

Packages you added for it stay, since other things may use them.
