//! The session's notification server: `org.freedesktop.Notifications` on the session bus, as the
//! Desktop Notifications spec (1.2) describes it. Apps call `Notify`; each notification goes to
//! the main loop, which pops it up and keeps it for the notification centre (`shell::notices`).
//!
//! zbus serves the bus from its own thread, so a slow client never holds up a frame.
//!
//! Each notification also carries where it came from: the sending process and the processes it
//! was started under, read from the kernel while the sender is still waiting for its reply. That
//! is how a notification from `notify-send` in a terminal finds the terminal's window, which an
//! app ID alone never could. A program working away from the terminal attached to it, which no
//! window is above, names that terminal's process with the `sender-pid` hint instead.

use std::{
    collections::{HashMap, VecDeque},
    os::{fd::AsFd, unix::fs::MetadataExt},
    path::Path,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU32, Ordering},
    },
};

use smithay::reexports::calloop::channel::Sender;
use zbus::{interface, message::Header, names::BusName};

use crate::{
    alert::{self, Sound},
    loose::Loose,
};

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// Notification IDs, shared by the bus and debug steps. Never 0, which the spec uses for "none".
static NEXT_ID: AtomicU32 = AtomicU32::new(1);
/// The connection, once the name is ours, for sending signals.
static CONNECTION: OnceLock<zbus::blocking::Connection> = OnceLock::new();

pub fn next_id() -> u32 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed).max(1)
}

/// A notification as an app sent it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Incoming {
    pub id: u32,
    pub app_name: String,
    /// An icon name, or a file's path or `file://` URI.
    pub app_icon: String,
    /// The `desktop-entry` hint: the app's desktop entry ID.
    pub desktop_entry: Option<String>,
    pub summary: String,
    pub body: String,
    /// It has a `default` action, invoked by clicking it.
    pub default_action: bool,
    /// Its other actions, identifier and label, shown as buttons.
    pub actions: Vec<(String, String)>,
    /// The `image-data` hint's picture.
    pub image: Option<Image>,
    /// The `image-path` hint: an icon name, or a file's path or URI.
    pub image_path: Option<String>,
    /// 0 low, 1 normal, 2 critical.
    pub urgency: u8,
    /// Pops up, but isn't kept.
    pub transient: bool,
    /// Stays after its action is invoked.
    pub resident: bool,
    /// Milliseconds: -1 for the server's choice, 0 for never.
    pub expire_timeout: i32,
    /// The `sound-file` or `sound-name` hint.
    pub sound: Option<Sound>,
    /// The `suppress-sound` hint.
    pub suppress_sound: bool,
    /// The process that sent it, then its parent, and so on up: nearest first. Empty when that
    /// couldn't be told for certain.
    pub origin: Vec<u32>,
    /// The plugin that sent it from its card, which isn't told of its own.
    pub plugin: Option<String>,
}

/// A picture sent as pixels: straight RGBA, 8 bits per channel.
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug)]
pub enum Event {
    Notify(Box<Incoming>),
    /// The app took its notification back.
    Close(u32),
}

/// Why a notification closed, numbered as the spec numbers them.
#[derive(Debug, Clone, Copy)]
pub enum Reason {
    Expired = 1,
    Dismissed = 2,
    Closed = 3,
}

struct Server {
    events: Mutex<Sender<Event>>,
    posted: Mutex<Posted>,
}

/// The notifications sandboxed programs sent lately, by the sender's name on the bus. IDs are
/// easily guessed, and a program in a sandbox may only replace or close its own: with another
/// app's, it could put its words in that app's place. Programs outside one may use any, as a
/// script that sends each update with a new `notify-send` has to.
#[derive(Default)]
struct Posted(VecDeque<(String, u32)>);

impl Posted {
    /// How many are remembered. One older than that is simply no longer its sender's to change.
    const MOST: usize = 512;

    fn owns(&self, sender: &str, id: u32) -> bool {
        self.0
            .iter()
            .any(|(by, posted)| *posted == id && by == sender)
    }

    /// The ID a sandboxed `sender`'s notification gets when it asks to replace `asked`.
    fn id(&mut self, sender: &str, asked: u32) -> u32 {
        if asked != 0 && self.owns(sender, asked) {
            return asked;
        }
        let id = next_id();
        self.0.push_back((sender.to_string(), id));
        if self.0.len() > Self::MOST {
            self.0.pop_front();
        }
        id
    }
}

/// The sender's name on the bus when it is in a sandbox, or can't be shown not to be in one;
/// `lineage` is its process and that one's ancestors.
fn sandboxed(header: &Header<'_>, lineage: &[u32]) -> Option<String> {
    let free = lineage
        .first()
        .is_some_and(|pid| crate::capture::unsandboxed_pid(*pid));
    (!free).then(|| header.sender().map(ToString::to_string).unwrap_or_default())
}

impl Server {
    fn send(&self, event: Event) {
        let _ = self.events.lock().unwrap().send(event);
    }
}

#[interface(name = "org.freedesktop.Notifications")]
impl Server {
    async fn get_capabilities(&self) -> Vec<String> {
        ["actions", "body", "icon-static", "persistence", "sound"]
            .map(String::from)
            .to_vec()
    }

    // The arguments are the D-Bus method's own.
    #[allow(clippy::too_many_arguments)]
    async fn notify(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, Loose>,
        expire_timeout: i32,
    ) -> u32 {
        let sender = origin(connection, &header).await;
        let id = match sandboxed(&header, &sender) {
            Some(name) => self.posted.lock().unwrap().id(&name, replaces_id),
            None if replaces_id != 0 => replaces_id,
            None => next_id(),
        };
        let text = |key: &str| hints.get(key).and_then(Loose::text).map(str::to_string);
        let flag = |key: &str| hints.get(key) == Some(&Loose::Flag(true));
        let incoming = Incoming {
            id,
            app_name: cut(app_name, NAME_CHARS),
            app_icon: cut(app_icon, PATH_CHARS),
            desktop_entry: text("desktop-entry").map(|entry| cut(entry, PATH_CHARS)),
            summary: cut(summary, SUMMARY_CHARS),
            body: cut(body, BODY_CHARS),
            default_action: has_default(&actions),
            actions: buttons(&actions),
            // Older apps use the spec's earlier names for the picture.
            image: ["image-data", "image_data", "icon_data"]
                .iter()
                .find_map(|key| hints.get(*key).and_then(image)),
            image_path: text("image-path")
                .or_else(|| text("image_path"))
                .map(|path| cut(path, PATH_CHARS)),
            urgency: urgency(hints.get("urgency")),
            transient: flag("transient"),
            resident: flag("resident"),
            expire_timeout,
            sound: text("sound-file")
                .as_deref()
                .and_then(alert::file_hint)
                .map(Sound::File)
                .or_else(|| text("sound-name").map(Sound::Name)),
            suppress_sound: flag("suppress-sound"),
            origin: joined(
                sender,
                hints
                    .get("sender-pid")
                    .and_then(pid_hint)
                    .map(|pid| named(Path::new("/proc"), pid))
                    .unwrap_or_default(),
            ),
            plugin: None,
        };
        self.send(Event::Notify(Box::new(incoming)));
        id
    }

    async fn close_notification(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        id: u32,
    ) {
        let sender = origin(connection, &header).await;
        if let Some(name) = sandboxed(&header, &sender)
            && !self.posted.lock().unwrap().owns(&name, id)
        {
            return;
        }
        self.send(Event::Close(id));
    }

    async fn get_server_information(&self) -> (String, String, String, String) {
        (
            "Slipstream".into(),
            "Slipstream".into(),
            env!("CARGO_PKG_VERSION").into(),
            "1.2".into(),
        )
    }
}

/// Takes the notification server's name on the session bus and serves it, sending what arrives to
/// `events`. If another notification server has the name, it says so in the log and gives up.
pub fn serve(events: Sender<Event>) {
    std::thread::spawn(move || {
        let server = Server {
            events: Mutex::new(events),
            posted: Mutex::default(),
        };
        let connection = zbus::blocking::connection::Builder::session()
            .and_then(|builder| builder.name(NAME))
            .and_then(|builder| builder.serve_at(PATH, server))
            .and_then(|builder| builder.build());
        match connection {
            Ok(connection) => {
                tracing::info!("serving notifications on the session bus");
                let _ = CONNECTION.set(connection);
            }
            Err(err) => tracing::warn!(
                "couldn't serve notifications (another notification server may have the name): \
                 {err}"
            ),
        }
    });
}

/// The process behind a message's sender and its ancestors, nearest first. The bus names the
/// process and pins it with a pidfd; the ancestry is read from `/proc` and kept only if that same
/// process is still running afterwards, so no pid in it can have been handed to another process in
/// the meantime. The sender is normally still there, since it's waiting for this call's reply.
pub(crate) async fn origin(connection: &zbus::Connection, header: &Header<'_>) -> Vec<u32> {
    let Some(sender) = header.sender() else {
        return Vec::new();
    };
    let Ok(bus) = zbus::fdo::DBusProxy::new(connection).await else {
        return Vec::new();
    };
    let Ok(credentials) = bus
        .get_connection_credentials(BusName::Unique(sender.clone()))
        .await
    else {
        return Vec::new();
    };
    let Some(pid) = credentials.process_id() else {
        return Vec::new();
    };
    // A bus without ProcessFD (dbus-daemon before 1.15.2) still names the pid; a pidfd opened
    // from it now pins whatever has that pid now, which the sender, waiting on its reply, still
    // does.
    let opened = match credentials.process_fd() {
        Some(_) => None,
        None => crate::capture::pidfd_open(pid),
    };
    let pidfd = match (credentials.process_fd(), &opened) {
        (Some(fd), _) => fd.as_fd(),
        (None, Some(fd)) => fd.as_fd(),
        (None, None) => return Vec::new(),
    };
    let chain = lineage(Path::new("/proc"), pid);
    if !crate::capture::still_running(pidfd) {
        return Vec::new();
    }
    chain
}

/// The pid in a `sender-pid` hint. libnotify sends it as a 64-bit integer; other senders pick
/// their own width, so any integer that could be a process other than init is taken.
fn pid_hint(value: &Loose) -> Option<u32> {
    let pid = u32::try_from(value.number()?).ok()?;
    (pid > 1).then_some(pid)
}

/// The process a `sender-pid` hint names and its ancestors, nearest first, if it is one of this
/// user's and still running once they've been read. libnotify names the sender itself; a program
/// that sends for a process elsewhere names that one.
fn named(proc: &Path, pid: u32) -> Vec<u32> {
    let Some(pidfd) = crate::capture::pidfd_open(pid) else {
        return Vec::new();
    };
    // SAFETY: getuid has no failure mode.
    let ours = std::fs::metadata(proc.join(pid.to_string()))
        .is_ok_and(|meta| meta.uid() == unsafe { libc::getuid() });
    if !ours {
        return Vec::new();
    }
    let chain = lineage(proc, pid);
    if !crate::capture::still_running(pidfd) {
        return Vec::new();
    }
    chain
}

/// Where a notification came from: the sender's own tree, which the bus vouches for, then the tree
/// a hint names, which nothing does. A window is looked for in that order, so a hint only counts
/// when no window is above the sender, and can never take a notification from the window it was
/// sent under.
fn joined(mut own: Vec<u32>, named: Vec<u32>) -> Vec<u32> {
    for pid in named {
        if !own.contains(&pid) {
            own.push(pid);
        }
    }
    own
}

/// How far up the process tree to look. Terminals, shells and the tools they run nest a handful
/// deep; this is plenty, and a bound however `/proc` reads.
const LINEAGE: usize = 32;

/// `pid`, its parent, and so on up to (not including) init, from `proc` (normally `/proc`). Empty
/// when `pid` itself isn't there.
pub fn lineage(proc: &Path, pid: u32) -> Vec<u32> {
    let mut chain = Vec::new();
    let mut next = pid;
    while next > 1 && chain.len() < LINEAGE && !chain.contains(&next) {
        // Only a process still there to read counts: one that has gone takes the chain with it.
        let Ok(stat) = std::fs::read_to_string(proc.join(next.to_string()).join("stat")) else {
            break;
        };
        chain.push(next);
        let Some(parent) = parent_of(&stat) else {
            break;
        };
        next = parent;
    }
    chain
}

/// The parent pid from a `/proc/<pid>/stat` line: `pid (comm) state ppid …`. The command name is
/// whatever the program called itself, spaces and parentheses included, so the fields are counted
/// from its last closing parenthesis.
pub(crate) fn parent_of(stat: &str) -> Option<u32> {
    let mut fields = stat[stat.rfind(')')? + 1..].split_whitespace();
    fields.next()?;
    fields.next()?.parse().ok()
}

/// Tells apps their notifications closed. Sent from a thread of its own, so the main loop never
/// waits on the bus.
pub fn closed(ids: Vec<u32>, reason: Reason) {
    let Some(connection) = CONNECTION.get().cloned() else {
        return;
    };
    if ids.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        for id in ids {
            let body = (id, reason as u32);
            if let Err(err) =
                connection.emit_signal(None::<&str>, PATH, NAME, "NotificationClosed", &body)
            {
                tracing::warn!(id, "couldn't send NotificationClosed: {err}");
            }
        }
    });
}

/// Tells an app one of its notification's actions was chosen.
pub fn invoked(id: u32, action: &str) {
    let Some(connection) = CONNECTION.get().cloned() else {
        return;
    };
    let action = action.to_string();
    std::thread::spawn(move || {
        let body = (id, action.as_str());
        if let Err(err) = connection.emit_signal(None::<&str>, PATH, NAME, "ActionInvoked", &body) {
            tracing::warn!(id, "couldn't send ActionInvoked: {err}");
        }
    });
}

/// The longest summary and body kept, in characters. Any app on the session bus can send a
/// notification, and every paint wraps its body, so a runaway one can't stall frames.
const SUMMARY_CHARS: usize = 256;
const BODY_CHARS: usize = 4096;

/// The longest app name kept, and the longest icon, entry or image name: a path no longer than
/// the system allows.
const NAME_CHARS: usize = 256;
const PATH_CHARS: usize = 4096;

/// `text` cut to at most `chars` characters, at a character's boundary.
fn cut(mut text: String, chars: usize) -> String {
    if let Some((at, _)) = text.char_indices().nth(chars) {
        text.truncate(at);
    }
    text
}

/// The most buttons a notification shows, and the longest label.
const BUTTONS: usize = 3;
const LABEL_CHARS: usize = 24;

/// The actions besides `default`, as identifier and label, for buttons: at most `BUTTONS`, each
/// label cut short, and none without a label.
fn buttons(actions: &[String]) -> Vec<(String, String)> {
    actions
        .as_chunks::<2>()
        .0
        .iter()
        .filter(|pair| pair[0] != "default" && !pair[1].trim().is_empty())
        .take(BUTTONS)
        .map(|pair| {
            (
                pair[0].clone(),
                cut(pair[1].trim().to_string(), LABEL_CHARS),
            )
        })
        .collect()
}

/// Whether the actions, identifier and label in turn, include `default`. An identifier left
/// without its label at the end still counts.
fn has_default(actions: &[String]) -> bool {
    actions.iter().step_by(2).any(|action| action == "default")
}

/// The `image-data` hint's picture.
fn image(value: &Loose) -> Option<Image> {
    let Loose::Picture((width, height, rowstride, _alpha, bits, channels, data)) = value else {
        return None;
    };
    decode(*width, *height, *rowstride, *bits, *channels, data)
}

/// How many bytes a picture of this shape takes, for one that adds up and is no bigger than an
/// icon needs.
fn needed(width: i32, height: i32, rowstride: i32, bits: i32, channels: i32) -> Option<usize> {
    if bits != 8 || !(3..=4).contains(&channels) || !(1..=1024).contains(&width) {
        return None;
    }
    if !(1..=1024).contains(&height) || rowstride <= 0 {
        return None;
    }
    let (h, stride) = (height as usize, rowstride as usize);
    let row = width as usize * channels as usize;
    if stride < row {
        return None;
    }
    (h - 1).checked_mul(stride)?.checked_add(row)
}

/// Straight RGBA from 8-bit RGB or RGBA rows, `rowstride` bytes apart. Nothing for a picture that
/// doesn't add up, or one far bigger than an icon needs.
fn decode(
    width: i32,
    height: i32,
    rowstride: i32,
    bits: i32,
    channels: i32,
    data: &[u8],
) -> Option<Image> {
    let needed = needed(width, height, rowstride, bits, channels)?;
    if data.len() < needed {
        return None;
    }
    let (w, h, stride, channels) = (
        width as usize,
        height as usize,
        rowstride as usize,
        channels as usize,
    );
    let mut rgba = Vec::with_capacity(w * h * 4);
    for row in 0..h {
        let start = row * stride;
        for pixel in data[start..start + w * channels].chunks_exact(channels) {
            let alpha = if channels == 4 { pixel[3] } else { 255 };
            rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], alpha]);
        }
    }
    Some(Image {
        width: w as u32,
        height: h as u32,
        rgba,
    })
}

/// The `urgency` hint: 0 low, 1 normal, 2 critical. The spec says a byte, but some apps send an
/// `i` or a `u`, and a critical notification mustn't be missed for that. Anything else is normal.
fn urgency(value: Option<&Loose>) -> u8 {
    value
        .and_then(Loose::number)
        .map_or(1, |level| level.clamp(0, 2) as u8)
}

/// Plain text from a summary or body. Slipstream doesn't offer markup, but some apps send it
/// anyway: its tags go (a line or paragraph break leaving a space, so words don't run together),
/// entities are decoded, and runs of white space become one space. A `<` that doesn't start one
/// of those tags stays as it is.
pub fn plain(text: &str) -> String {
    const TAGS: [&str; 9] = ["a", "b", "br", "i", "img", "p", "s", "span", "u"];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let tag_end = after.find('>').filter(|end| *end <= 512).filter(|end| {
            let name: String = after[..*end]
                .trim_start_matches('/')
                .chars()
                .take_while(|ch| ch.is_ascii_alphabetic())
                .collect();
            TAGS.contains(&name.to_ascii_lowercase().as_str())
        });
        match tag_end {
            Some(end) => {
                let name: String = after[..end]
                    .trim_start_matches('/')
                    .chars()
                    .take_while(|ch| ch.is_ascii_alphabetic())
                    .collect();
                if name.eq_ignore_ascii_case("br") || name.eq_ignore_ascii_case("p") {
                    out.push(' ');
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push('<');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    entities(&out)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// `text` with its entities decoded in one pass, so `&amp;lt;` is `&lt;` and not `<`: the named
/// ones markup uses, `&nbsp;`, and numeric ones in decimal or hex. One that isn't valid stays as
/// it was written.
fn entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let decoded = after
            .find(';')
            .filter(|end| *end <= 10)
            .and_then(|end| Some((entity(&after[..end])?, end)));
        match decoded {
            Some((ch, end)) => {
                out.push(ch);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity(name: &str) -> Option<char> {
    match name {
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "amp" => Some('&'),
        "nbsp" => Some(' '),
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code).filter(|ch| *ch != '\0')
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_is_dropped_but_a_plain_less_than_stays() {
        assert_eq!(
            plain("<b>Sam</b> said: <i>see you</i> at 10 &amp; bring\n tea"),
            "Sam said: see you at 10 & bring tea"
        );
        assert_eq!(plain("5 < 6 and 7 > 3"), "5 < 6 and 7 > 3");
        assert_eq!(plain("<a href=\"https://example.com\">link</a>"), "link");
    }

    #[test]
    fn rgb_rows_with_padding_decode_to_rgba() {
        // Two pixels per row, three bytes each, padded to a stride of 8.
        let data = [
            255, 0, 0, 0, 255, 0, 9, 9, //
            0, 0, 255, 1, 2, 3,
        ];
        let image = decode(2, 2, 8, 8, 3, &data).unwrap();
        assert_eq!((image.width, image.height), (2, 2));
        assert_eq!(&image.rgba[..8], &[255, 0, 0, 255, 0, 255, 0, 255]);
        assert_eq!(&image.rgba[8..], &[0, 0, 255, 255, 1, 2, 3, 255]);
        assert_eq!(decode(2, 2, 8, 8, 3, &data[..10]), None, "too short");
        assert_eq!(decode(2, 2, 8, 16, 3, &data), None, "16 bits a sample");
        assert_eq!(decode(2, 2, -1, 8, 3, &[0; 16]), None, "a negative stride");
        assert_eq!(
            decode(1024, 1024, i32::MAX, 8, 4, &[]),
            None,
            "a stride that overflows"
        );
    }

    #[test]
    fn plain_breaks_become_spaces() {
        assert_eq!(plain("a<br>b"), "a b");
        assert_eq!(plain("a<br/>b<BR />c"), "a b c");
        assert_eq!(plain("<p>First</p><p>Second</p>"), "First Second");
        assert_eq!(plain("keep<b>together</b>"), "keeptogether");
    }

    #[test]
    fn numeric_entities_decode() {
        assert_eq!(plain("it&#8217;s"), "it’s");
        assert_eq!(plain("&#x1F389; party&#X21;"), "🎉 party!");
        assert_eq!(plain("a&nbsp;b"), "a b");
        assert_eq!(plain("&amp;lt; stays &lt;"), "&lt; stays <");
        assert_eq!(
            plain("&#xZZ; &#99999999; &#0; &bogus; AT&T"),
            "&#xZZ; &#99999999; &#0; &bogus; AT&T",
            "invalid ones are left as written"
        );
    }

    #[test]
    fn urgency_as_i32_is_critical() {
        assert_eq!(urgency(Some(&Loose::Number(2))), 2);
        assert_eq!(urgency(Some(&Loose::Number(0))), 0);
        assert_eq!(
            urgency(Some(&Loose::Number(7))),
            2,
            "past critical is critical"
        );
        assert_eq!(urgency(Some(&Loose::Number(-3))), 0);
        assert_eq!(urgency(Some(&Loose::Text("high".into()))), 1);
        assert_eq!(urgency(None), 1);
    }

    #[test]
    fn stat_lines_with_awkward_command_names() {
        assert_eq!(parent_of("4242 (sh) S 4100 4242 4100 0 -1"), Some(4100));
        assert_eq!(
            parent_of("77 (a) b (c) R 12 77 12 0"),
            Some(12),
            "parentheses and spaces in the name"
        );
        assert_eq!(parent_of("77 (cut short"), None);
        assert_eq!(parent_of("77 (x) S"), None);
    }

    #[test]
    fn lineage_walks_up_to_init_and_stops_at_a_loop_or_a_gap() {
        let proc = slipstream_config::scratch::Scratch::new("lineage");
        let process = |pid: u32, parent: u32| {
            let dir = proc.join(pid.to_string());
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("stat"), format!("{pid} (tool) S {parent} 1 1 0")).unwrap();
        };
        // notify-send, a shell, a terminal, the session, init.
        process(300, 200);
        process(200, 100);
        process(100, 10);
        process(10, 1);
        assert_eq!(lineage(&proc, 300), [300, 200, 100, 10]);
        // A parent that has gone ends the chain where it is.
        process(400, 399);
        assert_eq!(lineage(&proc, 400), [400]);
        // Two that claim each other can't go round for ever.
        process(501, 502);
        process(502, 501);
        assert_eq!(lineage(&proc, 501), [501, 502]);
    }

    #[test]
    fn a_notification_sent_away_from_its_terminal_finds_it_after_the_senders_own_tree() {
        // A session in the background (40, 30) and the terminal attached to it (300, 200, 100).
        assert_eq!(
            joined(vec![40, 30], vec![300, 200, 100]),
            [40, 30, 300, 200, 100]
        );
        // libnotify names the sender itself: nothing is added twice.
        assert_eq!(
            joined(vec![300, 200, 100], vec![300, 200, 100]),
            [300, 200, 100]
        );
        // No hint, or one that couldn't be read: the sender's own tree as it was.
        assert_eq!(joined(vec![300, 200], Vec::new()), [300, 200]);
    }

    #[test]
    fn a_sender_pid_hint_is_read_at_any_integer_width() {
        assert_eq!(pid_hint(&Loose::Number(4242)), Some(4242));
        assert_eq!(pid_hint(&Loose::Number(-5)), None, "not a process");
        assert_eq!(
            pid_hint(&Loose::Number(1)),
            None,
            "init is never a window's"
        );
        assert_eq!(
            pid_hint(&Loose::Number(1 << 40)),
            None,
            "too large for a pid"
        );
        assert_eq!(
            pid_hint(&Loose::Text("4242".into())),
            None,
            "text isn't a pid"
        );
    }

    /// An `image-data` hint.
    fn hint(width: i32, height: i32, stride: i32, channels: i32, data: Vec<u8>) -> Loose {
        Loose::Picture((width, height, stride, channels == 4, 8, channels, data))
    }

    #[test]
    fn a_sandboxed_program_replaces_only_its_own() {
        let mut posted = Posted::default();
        let mine = posted.id(":1.5", 0);
        assert_eq!(posted.id(":1.5", mine), mine);
        assert_ne!(posted.id(":1.6", mine), mine);
        assert!(!posted.owns(":1.6", mine) && !posted.owns(":1.5", mine + 1));
    }

    #[test]
    fn image_data_becomes_a_picture() {
        let rgb = vec![
            255, 0, 0, 0, 255, 0, 9, 9, //
            0, 0, 255, 1, 2, 3, 9, 9,
        ];
        let image = super::image(&hint(2, 2, 8, 3, rgb)).expect("RGB with padding");
        assert_eq!(
            image.rgba,
            [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 1, 2, 3, 255]
        );
        let rgba = super::image(&hint(1, 2, 4, 4, vec![1, 2, 3, 4, 5, 6, 7, 8])).expect("RGBA");
        assert_eq!((rgba.width, rgba.height), (1, 2));
        assert_eq!(rgba.rgba, [1, 2, 3, 4, 5, 6, 7, 8]);
        let huge = hint(2000, 2000, 8000, 4, vec![0; 2000 * 2000 * 4]);
        assert_eq!(super::image(&huge), None, "far bigger than an icon");
    }

    #[test]
    fn an_odd_action_list_is_fine() {
        assert!(has_default(&["default".to_string()]));
        assert!(has_default(&[
            "reply".to_string(),
            "Reply".to_string(),
            "default".to_string()
        ]));
        assert!(!has_default(&["reply".to_string()]));
        assert!(!has_default(&[]));
    }

    #[test]
    fn long_text_is_cut_at_a_character() {
        let body = cut("é".repeat(10_000), BODY_CHARS);
        assert_eq!(body.chars().count(), 4096);
        assert_eq!(cut("short".to_string(), SUMMARY_CHARS), "short");
        let summary = cut("ab".repeat(200), SUMMARY_CHARS);
        assert_eq!(summary.len(), 256);
    }

    #[test]
    fn actions_besides_default_become_a_few_buttons() {
        let actions: Vec<String> = [
            "default",
            "Open",
            "reply",
            "Reply",
            "mute",
            "",
            "later",
            "Remind me in an hour or two",
            "archive",
            "Archive",
            "spam",
            "Spam",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let buttons = buttons(&actions);
        assert_eq!(
            buttons
                .iter()
                .map(|(id, _)| id.as_str())
                .collect::<Vec<_>>(),
            ["reply", "later", "archive"],
            "no default, none without a label, three at most"
        );
        assert_eq!(buttons[1].1.chars().count(), LABEL_CHARS);
    }
}
