# Everything a desktop needs

The detail the README doesn't stop for. Every keystroke mentioned here is in [the key list](keys.md).

[← back to the README](../README.md)

## Everyday tools, in full

The things you'd expect any desktop to do, each done the Slipstream way.

- **Snip, then watch it go.** **Super+Shift+S** freezes the screen: drag out a region, press the letter on a window, or Enter for the whole screen. The snip is saved and copied, and **the part you chose breaks into fragments that fly into the "saved" toast as streaks of light in their own colours** (with the code rain, they turn into rain glyphs).
- **Clipboard history that decodes.** **Super+V** lists the last 25 things you copied, text and pictures. **As you move through the list, each entry decodes out of rain glyphs into its text.** Enter pastes it into the app you're in. It's kept in memory only and forgotten at logout, and anything a password manager marks as secret is never kept.
- **An explorer that answers.** Type `12*7`, `15% of 80`, `5 km in miles` or `100f to c` into the explorer (**tap Super**), and the answer drifts into place, ready to copy. Type `:fire` and Enter types 🔥 into your app.
- **Floating windows that stay out of the way.** Dialogs open floating, centred over the window they belong to. Splash screens and picture-in-picture videos float too. **Super+Shift+V** floats or tiles any window, and **Super+Ctrl+V** moves the keyboard between the floating windows and the tiles. From a floating window, Super+arrows go to the next floating window that way, and with none there, back to the tiles. Floating windows move with their title bar or Super+drag, and can hang over the screen's edges as long as their title bar stays in reach. An app that leaves its title bar to the desktop gets one of Slipstream's while it floats, with minimise, maximise and close buttons, and a tint of your primary colour when it's the window you're using; double-click it, or press **Super+F**, to fill the screen and again to put it back, and take hold just outside an edge to resize.
- **A battery that looks after you.** Unplugged at 20%, **the living wallpaper visibly slows to half speed to save power.** At 5%, a card counts down a minute to sleep so your work survives in memory, and it ignores keys for its first moment, so nothing you're typing can answer it. On a charger the icon turns your primary colour with a bolt through it, and Settings → Power & lock has the whole story, from charge limit to battery health.
- **Plugins beside the clock.** Little apps of your own, or other people's, each add a card to a panel that opens under a chip beside the clock: lines, gauges and buttons, drawn in Slipstream's own style. The chip shows the headline of the one you choose and turns amber when one wants your attention. Each runs as a program of its own, in a sandbox that reaches only what it lists, and starts off until you turn it on. If its files change later, it switches itself off until you've had another look and turned it back on. Settings → Plugins says in plain words what each can do and how safe that is before you turn it on. A plugin can also add a tile to quick settings, answer the explorer after a word of its own, and do things on keys you choose. **Focus** comes with Slipstream: a timer for spells of work that keeps an honest log of where they went, in `~/Documents/Focus/log.md`.
- **Night light that follows the sun,** with no location needed: sunset and sunrise are worked out from your time zone. **The screen warms over half an hour at dusk, the way the light outside does,** rather than all at once.
- **Caps Lock you can't miss:** an amber chip on the bar, and the Caps Lock arrow in the lock screen's password box.
- **Awake keeps the screen on.** Hold Caps Lock and the desktop stays up and doesn't lock by itself, with an AWAKE chip on the bar to say so. Hold it again, or click the chip, to turn it off; it also ends when you lock, sleep or shut the lid. A quick press still turns capitals on and off.
- **Games and virtual machines behave.** Games can lock the mouse and virtual machines can take every key. **Super+Esc** always takes them back.

## Gravity

Slipstream has three ways of laying out a workspace. In **tiling**, windows go where you put them. On a **floating** workspace every window floats, new ones too, over each other where you leave them. Under **gravity**, the windows place themselves around the one that matters: in a grid, or with it in the centre, wide or in the spotlight, and the rest in orbit or down in a strip along the bottom.

Keep Super held after **Super+T** and the choices appear side by side, drawn from your own windows: tiling, floating, and gravity's four arrangements. Tap T or use the arrows to move along them, and the windows follow as you go. Let go of Super to keep one, or press Esc to put the workspace back as it was, floating windows included. After that a quick Super+T goes back to tiling, and the next one to the arrangement you kept. On an empty workspace a quick Super+T floats it, ready for what you open there.

Choosing floating, each window comes loose from where it was tiled, with a title bar if its app leaves that to the desktop, and tiling again puts each back in its tile. A short line over a workspace's number on the bar says it floats or has gravity on. A floating workspace has no focus ring: the window in front is the one you're using.

The same keys work in both, meaning what they mean there:

- **Super+[ and ]** resize a tile in tiling. Under gravity a window's size is its weight: heavier gives it more of the screen, lighter sends it into orbit around another window or down to the strip.
- **Super+Alt+arrows**, or dragging with Super held, swap a window with the one that way. Under gravity the places keep their roles, so moving a window into the centre makes it the centre.
- **Super+F** fills the area with the window, and back, in either.
- **Super+R** turns a tiling layout a quarter, every window going with it, and Super+Shift+R turns it back. That one is tiling's alone.

## The streams, in full

<table align="right">
<tr>
<td align="center"><img src="../assets/readme/streams-slipstream.webp" alt="The right edge of the screen in Slipstream's own effects: a window pours into a new stream beside two that are already running, each under its app's icon, and a moment later it comes back out. The busy app's stream pours fast, bright green streaks of light; the idle one sends a few slow grey ones." width="180"><br><sub>Slipstream</sub></td>
<td align="center"><img src="../assets/readme/streams-matrix.webp" alt="The same scene in the code rain: a window pours into a new stream of falling green code beside two that are already running, and comes back out. The busy app's rain falls fast and bright, the idle one slow and grey, and each stream spells out its app's name." width="180"><br><sub>Code rain</sub></td>
</tr>
</table>

Press **Super+M** and the window pours into a stream at the edge of the screen, under its app's icon, and keeps running there.

The stream is a live readout of that app: how hard it is working its processor, how fast its memory is changing and how much it is sending and receiving, whichever is busiest. Traffic by itself never fills the readout: a download at full speed reads as busy, a little over half way. An app that holds a lot and does nothing reads as idle, and a job that has just finished takes a few seconds to wind down. **Streaks of light fall at different depths, near ones wider, brighter and faster; an idle app sends a few slow grey ones, and a busy one pours bright green,** so a build finishing or a tab running away shows up out of the corner of your eye. The app's name runs down the card on its side like a book's spine, barely there while it's idle and glowing as the light passes. Rest the pointer on a stream to see what its app is using: memory, processor, and what it sends and receives. A click on a stream, or **Super+Shift+M**, brings the window back.

**Dock one to the bar.** **Super+W** sends the window you're in up to the bar, where it hangs at the top right as a pane of glass, in front of your windows and on every workspace. In the bar, beside the tray, is its stream, laid on its side: the same light a minimised window has, streaks or code rain as you've chosen, running along a short strip with the app's name in it, greener and faster the harder the app is working. Press it again for the next of three sizes, the largest a quarter of the screen. **Super+Shift+W** brings it back down as a standard window. It keeps the keyboard as it goes up. Super+arrows take the keyboard back to your tiles; Super+Up from the top row, Alt+Tab or a click on its strip puts it back in the pane. Docking a second window swaps the two. When your layout is reopened at login, it goes back up into the pane at the size it was. In bullet time the pane stays where it hangs and has a letter of its own, so it is chosen like any other window.

**Settings → Appearance → Effects** offers the code rain instead: falling green code rebuilt from xscreensaver's GLMatrix, the classic recreation of the film's effect, rather than random characters in a font. The same readout holds, and each stream spells out its app's name as it falls.

<br clear="right">

**Closing works the same way.** Close a window and it drops while a shower of streaks of light pours down through it, eating it away from the top; with the code rain, it's read out into falling code. Either way it goes with the scanlines and flicker of a failing CRT. Settings → Appearance turns it off; off, or with reduced motion, a closing window simply fades.

<img src="../assets/readme/close.webp" alt="A terminal full of text closes: a shower of green streaks of light pours down through it faster than it falls, biting it away from the top along a glowing edge, while the window beside it spreads out to take the space. Two streams of streaks run down the right edge of the screen." width="960">

## Bullet time, in full

<img src="../assets/readme/bullet.webp" alt="Bullet time: the desktop tips back into 3D with every workspace beside the last and an amber letter over each window, a key press glides the view across to the next workspace, and Enter drops back into it." width="960">

**Super+Tab** tilts the whole desktop back into 3D, with every workspace laid out side by side and a letter on each window. Press the letter and you're there. Or move windows between workspaces, weigh them, minimise or close them from the overview.

While it's open, **everything on screen drops to a quarter of its speed**: window animations, the rain, the wallpaper. When you leave, the clock catches back up to where it would have been, smoothly and with no jump.

## Concentration, in full

<img src="../assets/readme/concentration.webp" alt="Typing in a terminal while the bell on the bar counts three notifications and nothing pops up. At the pause, one card appears: 3 while you were typing." width="960">

Most desktops let any app break your train of thought at any moment. Slipstream doesn't.

- **Notifications that arrive while you type wait for a natural pause**, then come up as one card. The bell counts them straight away, and Super+N shows them any time. Critical ones never wait, and nothing waits more than 15 minutes.
- **Windows you didn't ask for don't take the screen or the keyboard.** An app opening a window by itself, or a window from another app while you type, pours into a stream at the edge with a toast instead. Windows you open yourself, dialogs of the app you're in, and anything that appears just after a click still come straight to you.
- **Slipstream knows you're typing because keys are arriving somewhere, never because of which keys they are.** You count as typing until you pause for 15 seconds, use a shortcut, click, open something with Enter, or move to another window.

Settings → Notifications has the switches.

## And everything else

Slipstream is a complete desktop session of its own, written in Rust on [Smithay](https://github.com/Smithay/smithay): compositor, bar, notifications, lock screen and Settings app.

- **Tiling** across named workspaces (up to 20), several screens, a laptop lid that hands the workspace over to the external screen, fullscreen, and X11 apps through XWayland.
- **App explorer** (tap Super): every installed app, Flatpaks included, plus Settings by page or by setting (`night light`, `wallpaper`), files and folders in your home folder, sums, unit conversions and emoji. Lock screen, quick settings and log out are there too, with their keys. Type a command that matches nothing else and Enter runs it. Type or paste (**Ctrl+V**) the path of a file or folder and Enter opens it, or runs it if it's a program.
- **A tour** (Super+K, then Enter) for anyone new to tiling, in fourteen short lessons and five parts: the basics (starting with whether the keys follow Windows, a Mac or Omarchy), arranging, getting around, the places a window can be besides a tile (floating, in a stream, docked to the bar), and what's good to know. Each lesson says why the desktop works the way it does before what to press, with a note for hands that know Windows, and plays out on a miniature of the desktop with its bar, apps that look like apps, your primary colour and your chosen effects. A lesson's own keys play its move on the miniature, never on your real windows.
- **Hide everything** (Super+H): every window on the workspace pours into a stream at once, and the same windows come back on the next press. Windows' "minimise all", where Super+M is one window.
- **The way out** (Ctrl+Alt+Del): lock, log out, restart or shut down, on one card. Every app is asked to close first and waited for, and anything that doesn't close is named, as is an app that has asked for the session not to end yet, with its reason. Your layout can be reopened at the next login. If you run an AI agent of your own in a terminal, [its session can come back with it](help.md#bringing-an-ai-agents-session-back) (on its own this does nothing), and [one that works in the background keeps going while you're logged out](help.md#keeping-an-ai-agent-working-while-youre-logged-out).
- **Alt+Tab** deals the windows on your workspace as a deck of glass panes, minimised ones and the docked pane included, each Tab sending the front one round to the back; with reduced motion it's a flat card. Alt+F4, Super+arrows and the rest of the Windows keys you already know work too, with tiles moved and resized from the keyboard. Settings → Shortcuts switches every key to a Mac's habits or Omarchy's instead ([every key](keys.md)). Two tiles swapped with Super+Alt+arrows pass through each other.
- **Bar and quick settings** (Super+A): clock and calendar, Wi-Fi, Bluetooth, volume, brightness, night light (on a schedule if you like), power mode. Media keys work with any player that speaks MPRIS.
- **Notifications** (Super+N): pop-ups with action buttons, sounds from your sound theme, a notification centre, do not disturb. Each notification knows the window it came from, even `notify-send` in a terminal or a program working in the background for one, and opening it takes you there. The centre also lists [the apps running in the background](help.md#apps-running-in-the-background), tray icons and their menus included.
- **The app you're using can show you another window** for a moment, over the session bus: the window holding a process slides into view, raised and ringed, while your keys stay with the app that asked. [How to ask](help.md#showing-another-window-from-your-app).
- **Lock screen** (Super+L), before sleep and optionally after a while idle.
- **The screens turn off when nobody's there:** after 15 minutes with no input (Settings → Power & lock), and a minute after the lock screen comes up. Awake, a fullscreen window, a playing video or an app that asks, Flatpaks included, holds it off; any key or movement lights them again.
- **Your own picture behind your windows** (Settings → Wallpaper): choose any picture your system can open and it's shown instead of the living wallpaper, covering the screen or shown whole. Remove it and the living wallpaper is back. When you step away, the living wallpaper still comes in.
- **Screenshots and snips** (Print, Super+Shift+S), saved to Pictures/Screenshots and copied, and F7 while the wallpaper is showing for a screenshot of it.
- **Zoom** (Super+= and Super+-, or Super and the wheel): the whole screen magnified around the pointer, so moving the pointer moves the view. Super+0 puts it back.
- **Three-finger swipes** on a touchpad follow your fingers: left and right for the next or previous workspace, up for bullet time and down to leave it. In bullet time, swiping sideways looks at the next workspace.
- **Mouse & keyboard** (Settings): pointer speed, scrolling and tap to click, and keyboard layouts, taking effect straight away. Alt+Shift switches layout, and a card says which one you're on now.
- **Apps at login:** whatever is in your own `~/.config/autostart` starts when you log in, with or without systemd. Programs you install can add theirs to the system's folder too; Settings → Session can leave those out.
- **Shortcuts that open apps.** Settings → Shortcuts gives any app keys of its own. An app that asks the system for a shortcut gets a card for you to approve, and Settings lists what each app was given, with a way to take it back.
- **Games:** a fullscreen game can vary the refresh rate on screens that support it, explicit sync is offered on GPUs that do, and fullscreen windows are offered formats the screen can show directly.
- **Screens** (Settings → Screens): resolution, refresh rate and scale per screen, and where each one sits so the pointer and Super+arrows cross between them the way they really are on your desk. A screen is remembered by what it reports about itself, so moving it to another port keeps its settings.
- **Works with the wider Wayland world:** input methods (IBus, fcitx5) and on-screen keyboards, remote control and shared mice with wayvnc, wlrctl, warpd and lan-mouse (not from inside a Flatpak, a snap or one of Slipstream's plugins), launchers and pickers that use layer shell (fuzzel, wofi, slurp), cursor themes by name, and frame timing for smooth video.
- **And with the tools you already have:** screenshot and screen-recording tools that speak `wlr-screencopy` (`grim`, `wf-recorder` and the scripts built on them), idle tools (`swayidle`), and colour-temperature tools (`wlsunset`, `gammastep`), which Slipstream's own night light steps aside for while they are running. Tools that need dmabuf, `wl-screenrec` among them, don't work yet. Each app Slipstream starts runs in a systemd scope of its own, named after it, so `systemd-cgtop` shows what each one is using.
- **Nothing records your screen without being asked.** A program that asks puts up a card naming it, with "until you log out" or "always allow". What has been allowed is listed in Settings → Session, where an answer can be taken back.
- **Administrator passwords on a card of the desktop's own:** installing software or changing a system setting asks for your password on one card, with the reason the system gives. A wrong password says so and lets you try again.
- **Colour themes** (Settings → Appearance): ten sets of three colours that go together, or any primary colour on a rainbow with the other two chosen to match. The whole desktop follows them, Settings included; screen sharing's red stays red.
- **Seven bar styles** (Settings → Appearance): the focus bar, which quietens while you type; standard, the same bar without the quietening; the stream tube, your bar on the face of an old picture tube with faint threads of light coming towards you; the glitch tube, the same tube behaving like an old monitor; the wind tunnel, frosted glass with slow smoke and laser light drifting through it; a floating strip clear of the screen's edges, lined up with the windows below; or islands floating round just what's on the bar.
- **Apps match the desktop's dark look and your colours**: every app that asks the desktop is told to be dark, from GTK and Qt apps to browsers and anything packaged as a Flatpak, and an app that asks for an accent colour is given your primary colour, live as you change it. Apps built with libadwaita take whichever of their own accent colours is nearest.
- **Screen sharing** through xdg-desktop-portal-wlr, with Slipstream's own picker for a whole screen or a single window, and a red pill on the bar that stops every share. It works end to end in testing, but is still new with real apps.
- **Settings** (Super+I): applied the moment you change them, and saved as plain text in `~/.config/slipstream/settings.toml`. Its About page shows Slipstream's Featherweight score: how light it is in real use next to other desktops.
- **Plugins of your own** beside the clock, written in anything that can print a line of JSON. [How to write one](plugins.md).
- **Every effect has a reduced-motion version**, switched live from Settings.


