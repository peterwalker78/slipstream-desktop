//! Reading and writing the real file, in a scratch folder under `target/`.

use std::path::PathBuf;

use slipstream_config::{
    Appearance, Borders, Clipboard, Display, Effects, Lock, Motion, NightSchedule, Notifications,
    Session, Settings, Sound, Wallpaper, read, write,
};

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn a_missing_file_means_every_default() {
    let dir = scratch("missing");
    assert_eq!(
        read(&dir.join("settings.toml")).unwrap(),
        Settings::default()
    );
}

#[test]
fn written_settings_read_back_and_leave_nothing_else_behind() {
    let dir = scratch("written");
    let path = dir.join("slipstream").join("settings.toml");
    let settings = Settings {
        appearance: Appearance {
            bar_style: slipstream_config::BarStyle::FloatingStrip,
            background_apps_on_bar: true,
        },
        wallpaper: Wallpaper {
            fade_after_secs: 600,
            variations: vec!["vortex".into()],
            change_every_mins: 30,
            picture: "/home/someone/Pictures/lake.webp".into(),
            picture_fit: slipstream_config::PictureFit::Fit,
        },
        motion: Motion {
            reduced: true,
            effects: Effects::Slipstream,
            close_into_rain: false,
        },
        display: Display {
            night_light: true,
            night_light_schedule: NightSchedule::Sunset,
            ..Default::default()
        },
        notifications: Notifications {
            do_not_disturb: true,
            wait_while_typing: false,
            longest_wait_mins: 5,
            sounds: false,
            sound_theme: "harbour".into(),
            ding: "glass".into(),
        },
        borders: Borders {
            selected_tile: "#3cf0c0".into(),
            bullet_time: "#ff9b3d".into(),
            accent: "#ff9b3d".into(),
        },
        session: Session {
            remember: true,
            reopen_without_asking: true,
            others_autostart: true,
        },
        lock: Lock {
            after_idle_mins: 15,
            before_sleep: false,
        },
        sound: Sound {
            volume_blip: false,
            volume_step: 10,
            muffle_bullet_time: false,
            click: "pop".into(),
        },
        clipboard: Clipboard { history: false },
        privacy: Default::default(),
        plugins: Default::default(),
        workspaces: Default::default(),
        keys: Default::default(),
        mouse: Default::default(),
        touchpad: Default::default(),
        keyboard: Default::default(),
    };
    write(&path, &settings).unwrap();
    assert_eq!(read(&path).unwrap(), settings);

    write(&path, &Settings::default()).unwrap();
    assert_eq!(read(&path).unwrap(), Settings::default());
    let names: Vec<_> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["settings.toml"]);
}
