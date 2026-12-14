//! The autostart folders, read by Slipstream itself where no systemd user manager starts them.
//!
//! With systemd, `slipstream-autostart.target` pulls in `xdg-desktop-autostart.target`, whose
//! units systemd's xdg-autostart generator writes from the same folders. Without one (OpenRC,
//! runit, s6, busybox init), nothing else would start them, so this follows the Desktop
//! Application Autostart Specification: the user's folder first, then each system folder, the
//! first entry with a file name winning even when it hides the app, and an entry skipped when it
//! is hidden, meant for other desktops, missing its program (`TryExec`), or turned off with
//! `X-GNOME-Autostart-enabled=false`. Unlike the explorer, `NoDisplay` doesn't matter: it only
//! keeps an entry out of menus. GNOME's extensions beyond that (`X-GNOME-Autostart-Phase`,
//! `AutostartCondition`) aren't read, so an entry the generator would leave to gnome-session, such
//! as the accessibility bus, starts here: without systemd, nothing else would start it.
//!
//! With `others-autostart` off in `[session]`, only the person's own folder is read, with or
//! without systemd: Slipstream starts those itself and never asks systemd for the rest.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use crate::{apps, launch};

/// One app to start: its desktop file ID and its command, field codes removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub exec: Vec<String>,
    pub terminal: bool,
}

/// The autostart folders, most important first: the user's, then the system's unless `own_only`.
pub fn dirs(own_only: bool) -> Vec<PathBuf> {
    let mut bases = vec![slipstream_config::xdg_home("XDG_CONFIG_HOME", ".config")];
    if !own_only {
        bases.extend(slipstream_config::xdg_dirs("XDG_CONFIG_DIRS", "/etc/xdg"));
    }
    bases
        .into_iter()
        .map(|base| base.join("autostart"))
        .collect()
}

/// Starts every app the autostart folders hold for this desktop: the person's own alone when
/// `own_only`.
pub fn start_all(own_only: bool) {
    let entries = entries(
        &dirs(own_only),
        &apps::current_desktops(),
        &read_entry,
        launch::installed,
    );
    tracing::info!(
        count = entries.len(),
        "starting the autostart apps ourselves"
    );
    for entry in entries {
        if launch::app(&entry.id, &entry.exec, entry.terminal, launch::ignore()).is_err() {
            tracing::warn!(id = entry.id, "couldn't start an autostart app");
        }
    }
}

fn read_entry(path: &Path) -> Option<String> {
    let bytes =
        slipstream_config::files::read_small(path, slipstream_config::files::DESKTOP_ENTRY_LIMIT)
            .ok()?;
    String::from_utf8(bytes).ok()
}

/// The entries in `dirs` to start on `desktops`, in file-name order within each folder.
pub fn entries(
    dirs: &[PathBuf],
    desktops: &[String],
    read: &dyn Fn(&Path) -> Option<String>,
    installed: impl Fn(&str) -> bool + Copy,
) -> Vec<Entry> {
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for dir in dirs {
        let Ok(listing) = fs::read_dir(dir) else {
            continue;
        };
        let mut names: Vec<String> = listing
            .flatten()
            .filter_map(|item| item.file_name().into_string().ok())
            .filter(|name| name.ends_with(".desktop"))
            .collect();
        names.sort();
        for name in names {
            if !seen.insert(name.clone()) {
                continue;
            }
            let id = name.trim_end_matches(".desktop");
            if let Some(text) = read(&dir.join(&name)) {
                found.extend(entry(id, &text, desktops, installed));
            }
        }
    }
    found
}

/// One autostart entry, or `None` if it shouldn't start on `desktops`.
pub fn entry(
    id: &str,
    text: &str,
    desktops: &[String],
    installed: impl Fn(&str) -> bool,
) -> Option<Entry> {
    let fields = apps::entry_fields(text);
    let get = |key: &str| fields.get(key).copied();
    let list = |key: &str| get(key).map(apps::split_list).unwrap_or_default();
    if get("Type").is_some_and(|kind| kind != "Application")
        || get("Hidden") == Some("true")
        || get("X-GNOME-Autostart-enabled") == Some("false")
    {
        return None;
    }
    let only = list("OnlyShowIn");
    if !only.is_empty() && !only.iter().any(|desktop| desktops.contains(desktop)) {
        return None;
    }
    if list("NotShowIn")
        .iter()
        .any(|desktop| desktops.contains(desktop))
    {
        return None;
    }
    if get("TryExec").is_some_and(|program| !installed(program)) {
        return None;
    }
    let icon = get("Icon").filter(|icon| !icon.is_empty());
    let exec = apps::command(get("Exec")?, get("Name").unwrap_or(id), icon);
    if exec.is_empty() {
        return None;
    }
    Some(Entry {
        id: id.to_string(),
        exec,
        terminal: get("Terminal") == Some("true"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desktops() -> Vec<String> {
        vec!["Slipstream".to_string()]
    }

    fn started(extra: &str) -> Option<Entry> {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=Sync\nExec=sync-daemon --quiet %U\n{extra}\n"
        );
        entry("sync", &text, &desktops(), |program| program != "missing")
    }

    #[test]
    fn an_entry_starts_its_command_without_field_codes() {
        let found = started("").unwrap();
        assert_eq!(found.exec, ["sync-daemon", "--quiet"]);
        assert!(!found.terminal);
    }

    #[test]
    fn a_shell_command_runs_as_written() {
        let text =
            "[Desktop Entry]\nType=Application\nName=Script\nExec=sh -c \"$HOME/bin/start.sh\"\n";
        let found = entry("script", text, &desktops(), |_| true).unwrap();
        assert_eq!(found.exec, ["sh", "-c", "$HOME/bin/start.sh"]);
    }

    #[test]
    fn entries_meant_to_stay_off_are_skipped() {
        assert!(started("Hidden=true").is_none());
        assert!(started("X-GNOME-Autostart-enabled=false").is_none());
        assert!(started("OnlyShowIn=GNOME;KDE;").is_none());
        assert!(started("NotShowIn=Slipstream;").is_none());
        assert!(started("TryExec=missing").is_none());
        assert!(started("OnlyShowIn=GNOME;Slipstream;").is_some());
        assert!(started("X-GNOME-Autostart-enabled=true").is_some());
    }

    #[test]
    fn only_your_own_folder_when_others_are_off() {
        let own = dirs(true);
        assert_eq!(own.len(), 1);
        assert!(own[0].ends_with("autostart"));
        let all = dirs(false);
        assert_eq!(all[0], own[0]);
        assert!(all.len() > 1);
    }

    #[test]
    fn an_entry_kept_out_of_menus_still_starts() {
        assert!(started("NoDisplay=true").is_some());
    }

    #[test]
    fn the_users_folder_overrides_the_systems_by_file_name() {
        let root = slipstream_config::scratch::Scratch::new("autostart");
        let user = root.join("home");
        let system = root.join("etc");
        fs::create_dir_all(&user).unwrap();
        fs::create_dir_all(&system).unwrap();
        let app =
            |exec: &str| format!("[Desktop Entry]\nType=Application\nName=App\nExec={exec}\n");
        fs::write(system.join("agent.desktop"), app("system-agent")).unwrap();
        fs::write(
            user.join("agent.desktop"),
            format!("{}Hidden=true\n", app("system-agent")),
        )
        .unwrap();
        fs::write(system.join("applet.desktop"), app("applet")).unwrap();
        fs::write(user.join("mine.desktop"), app("mine --now")).unwrap();
        fs::write(user.join("notes.txt"), "not an entry").unwrap();

        let found = entries(
            &[user, system],
            &desktops(),
            &|path| fs::read_to_string(path).ok(),
            |_| true,
        );
        let ids: Vec<&str> = found.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(ids, ["mine", "applet"]);
    }
}
