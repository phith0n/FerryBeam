#!/usr/bin/env python3
"""Screenshots and input for a GNOME Wayland session, from a shell in that
session: over SSH, with the session's bus address
(DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/<uid>/bus). Used to check the
Linux app on a real desktop without a person at it (docs/development/testing.md).

It talks to Mutter's RemoteDesktop and ScreenCast interfaces, which GNOME
offers to programs of the session without asking; while it runs, the panel
shows the screen-sharing indicator. Needs python3-gi, gir1.2-gtk-3.0,
gstreamer1.0-tools, gstreamer1.0-pipewire and gstreamer1.0-plugins-good.

  linux_guictl.py ACTION [ARGS] [ACTION [ARGS] ...]

  shot FILE.png       save the screen
  move X Y            move the pointer (screen pixels)
  click X Y [right]   move there and click
  key NAME            press and release a key (GDK name: Return, Escape, F4, a)
  combo A+B+C         hold the first keys and press the last (alt+F4, super+Up)
  type TEXT           type ASCII text
  sleep SECONDS
"""
import subprocess
import sys
import time

import gi

gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, Gio, GLib  # noqa: E402

RD = "org.gnome.Mutter.RemoteDesktop"
SC = "org.gnome.Mutter.ScreenCast"
MODIFIERS = {"alt": "Alt_L", "ctrl": "Control_L", "shift": "Shift_L", "super": "Super_L"}
BUTTON_LEFT = 0x110
BUTTON_RIGHT = 0x111

if len(sys.argv) < 2:
    sys.exit(__doc__)

bus = Gio.bus_get_sync(Gio.BusType.SESSION)


def call(dest, path, iface, method, args=None):
    return bus.call_sync(dest, path, iface, method, args, None, Gio.DBusCallFlags.NONE, 10000, None)


def first_monitor():
    state = call("org.gnome.Mutter.DisplayConfig", "/org/gnome/Mutter/DisplayConfig",
                 "org.gnome.Mutter.DisplayConfig", "GetCurrentState").unpack()
    return state[1][0][0][0]


# One remote-desktop session (input) with a screen cast of the first monitor
# tied to it (pictures, and the stream absolute pointer positions refer to).
rd = call(RD, "/org/gnome/Mutter/RemoteDesktop", RD, "CreateSession").unpack()[0]
session_id = call(RD, rd, "org.freedesktop.DBus.Properties", "Get",
                  GLib.Variant("(ss)", (RD + ".Session", "SessionId"))).unpack()[0]
sc = call(SC, "/org/gnome/Mutter/ScreenCast", SC, "CreateSession",
          GLib.Variant("(a{sv})", ({"remote-desktop-session-id": GLib.Variant("s", session_id)},))).unpack()[0]
stream = call(SC, sc, SC + ".Session", "RecordMonitor",
              GLib.Variant("(sa{sv})", (first_monitor(), {"cursor-mode": GLib.Variant("u", 1)}))).unpack()[0]

node = [None]
loop = GLib.MainLoop()


def on_stream(_connection, _sender, _path, _iface, _signal, params):
    node[0] = params.unpack()[0]
    loop.quit()


bus.signal_subscribe(SC, SC + ".Stream", "PipeWireStreamAdded", stream, None, 0, on_stream)
call(RD, rd, RD + ".Session", "Start")
GLib.timeout_add_seconds(5, loop.quit)
loop.run()
if node[0] is None:
    sys.exit("no screen stream")


def session(method, signature, *values):
    call(RD, rd, RD + ".Session", method, GLib.Variant(signature, values))


def move(x, y):
    session("NotifyPointerMotionAbsolute", "(sdd)", stream, float(x), float(y))
    time.sleep(0.15)


def keysym(name):
    value = Gdk.keyval_from_name(name)
    if value in (0, Gdk.KEY_VoidSymbol):
        sys.exit(f"unknown key {name}")
    return value


def press(name, down):
    session("NotifyKeyboardKeysym", "(ub)", keysym(name), down)
    time.sleep(0.05)


def tap(name):
    press(name, True)
    press(name, False)


def shot(path):
    grab = subprocess.Popen(
        ["gst-launch-1.0", "-q", "pipewiresrc", f"path={node[0]}", "num-buffers=4", "!",
         "videoconvert", "!", "pngenc", "!", "multifilesink", f"location={path}"],
        stderr=subprocess.PIPE)
    # Mutter sends a frame only when the screen changes; the pointer moving
    # one pixel and back is enough.
    for _ in range(12):
        time.sleep(0.25)
        session("NotifyPointerMotionRelative", "(dd)", 1.0, 0.0)
        session("NotifyPointerMotionRelative", "(dd)", -1.0, 0.0)
        if grab.poll() is not None:
            break
    try:
        grab.wait(timeout=8)
    except subprocess.TimeoutExpired:
        grab.kill()
        sys.exit("screenshot timed out: " + grab.stderr.read().decode()[-300:])


args = sys.argv[1:]
while args:
    action = args.pop(0)
    if action == "shot":
        shot(args.pop(0))
    elif action == "move":
        move(args.pop(0), args.pop(0))
    elif action == "click":
        move(args.pop(0), args.pop(0))
        button = BUTTON_LEFT
        if args and args[0] == "right":
            args.pop(0)
            button = BUTTON_RIGHT
        session("NotifyPointerButton", "(ib)", button, True)
        time.sleep(0.05)
        session("NotifyPointerButton", "(ib)", button, False)
        time.sleep(0.2)
    elif action == "key":
        tap(args.pop(0))
    elif action == "combo":
        *held, last = args.pop(0).split("+")
        for name in held:
            press(MODIFIERS.get(name.lower(), name), True)
        tap(MODIFIERS.get(last.lower(), last))
        for name in reversed(held):
            press(MODIFIERS.get(name.lower(), name), False)
    elif action == "type":
        for char in args.pop(0):
            tap({" ": "space"}.get(char, char))
    elif action == "sleep":
        time.sleep(float(args.pop(0)))
    else:
        sys.exit(f"unknown action {action}")

call(RD, rd, RD + ".Session", "Stop")
