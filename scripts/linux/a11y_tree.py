"""usage: a11y_tree.py [--enable]

Prints, as JSON, the named controls of every window the apps on this D-Bus
session expose through AT-SPI, in the shape scripts/lib/gpui-ux-probe.swift
prints for macOS: {"windows": [{"title", "nodes": [{"role", "label", "value",
"x", "y", "w", "h"}]}]}, with points measured from the window's top left. Web
pages are left out. --enable first turns accessibility on for the session, as a
screen reader does. Needs at-spi2-core, python3-gi and gir1.2-atspi-2.0. The
values of text fields are printed, so its output belongs in memory, not a log."""

import json
import sys

import gi

gi.require_version('Atspi', '2.0')
from gi.repository import Atspi, Gio, GLib

MAX_NODES = 4000
MAX_DEPTH = 40


def enable():
    bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
    wanted = GLib.Variant('(ssv)', ('org.a11y.Status', 'IsEnabled', GLib.Variant('b', True)))
    bus.call_sync('org.a11y.Bus', '/org/a11y/bus', 'org.freedesktop.DBus.Properties', 'Set',
                  wanted, None, Gio.DBusCallFlags.NONE, 10_000, None)


def value_of(node):
    try:
        text = node.get_text_iface()
        return Atspi.Text.get_text(text, 0, -1) if text else ''
    except GLib.Error:
        return ''


def describe(node, origin):
    box = node.get_extents(Atspi.CoordType.WINDOW)
    return {
        'role': node.get_role_name() or '', 'label': node.get_name() or '', 'value': value_of(node),
        'x': box.x - origin[0], 'y': box.y - origin[1], 'w': box.width, 'h': box.height,
    }


def visit(node, origin, rows, depth):
    if node is None or depth > MAX_DEPTH or len(rows) >= MAX_NODES:
        return
    try:
        if node.get_role() == Atspi.Role.DOCUMENT_WEB:
            return
        rows.append(describe(node, origin))
        children = node.get_child_count()
    except GLib.Error:
        return
    for index in range(children):
        try:
            child = node.get_child_at_index(index)
        except GLib.Error:
            continue
        visit(child, origin, rows, depth + 1)


def windows():
    found = []
    desktop = Atspi.get_desktop(0)
    for index in range(desktop.get_child_count()):
        app = desktop.get_child_at_index(index)
        if app is None:
            continue
        for place in range(app.get_child_count()):
            try:
                window = app.get_child_at_index(place)
                box = window.get_extents(Atspi.CoordType.WINDOW)
                title = window.get_name() or ''
            except (GLib.Error, AttributeError):
                continue
            rows = []
            visit(window, (box.x, box.y), rows, 0)
            found.append({'title': title, 'nodes': rows})
    return found


def main(argv):
    if argv not in ([], ['--enable']):
        print(__doc__, file=sys.stderr)
        return 64
    if argv:
        enable()
    Atspi.init()
    json.dump({'windows': windows()}, sys.stdout)
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
