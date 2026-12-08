"""Drive the installed Block Flow UI with platform accessibility and input."""

import argparse
import csv
import json
import math
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time
import xml.etree.ElementTree as ET


TITLE = "Block Flow & Sankey"


def wait_for(description, check, timeout=25):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        result = check()
        if result:
            return result
        time.sleep(0.15)
    raise RuntimeError(f"Timed out waiting for {description}")


class Windows:
    def __init__(self):
        import uiautomation

        self.api = uiautomation
        self.window_handle = None

    def window(self, pid):
        window = self.api.WindowControl(searchDepth=1, Name=TITLE)
        if window.Exists(0, 0) and window.ProcessId == pid:
            self.window_handle = window.NativeWindowHandle
            return window
        return None

    def nodes(self, root):
        return (node for node, _ in self.api.WalkControl(root, includeTop=True))

    def name(self, node):
        return node.Name

    def role(self, node):
        return node.ControlTypeName.removesuffix("Control").lower()

    def visible(self, node):
        return not node.IsOffscreen

    def click(self, node):
        # Use the provider's actions independently of display scaling or focus.
        for pattern_id, action in (
            (self.api.PatternId.InvokePattern, "Invoke"),
            (self.api.PatternId.TogglePattern, "Toggle"),
            (self.api.PatternId.SelectionItemPattern, "Select"),
        ):
            pattern = node.GetPattern(pattern_id)
            if pattern is not None:
                getattr(pattern, action)()
                return
        expand = node.GetPattern(self.api.PatternId.ExpandCollapsePattern)
        if expand and expand.ExpandCollapseState == self.api.ExpandCollapseState.Collapsed:
            expand.Expand()
            return

        # AccessKit reports plain egui combo boxes as LeafNode, so their
        # ExpandCollapse pattern cannot open them. Use their accessible bounds.
        self.click_bounds(node)

    def choose(self, node):
        # A pointer selection closes the egui popup. Activating an option with
        # UI Automation can leave the popup over the next control.
        self.click_bounds(node)

    def click_bounds(self, node):
        import ctypes
        from ctypes.wintypes import POINT

        rect = node.BoundingRectangle
        point = POINT((rect.left + rect.right) // 2, (rect.top + rect.bottom) // 2)
        assert ctypes.windll.user32.ScreenToClient(
            ctypes.c_void_p(self.window_handle), ctypes.byref(point)
        )
        position = (point.y & 0xFFFF) << 16 | (point.x & 0xFFFF)
        for message, flags in ((0x0200, 0), (0x0201, 1), (0x0202, 0)):
            # WM_MOUSEMOVE, WM_LBUTTONDOWN (MK_LBUTTON), WM_LBUTTONUP
            assert self.api.PostMessage(self.window_handle, message, flags, position)
            time.sleep(0.1)

    def number(self, node, value):
        node.GetPattern(self.api.PatternId.RangeValuePattern).SetValue(value)

    def file_dialog(self, title, path):
        dialog = self.api.WindowControl(searchDepth=2, Name=title, ClassName="#32770")
        wait_for(title, lambda: dialog.Exists(0, 0))

        def find_filename():
            edit = dialog.ComboBoxControl(AutomationId="1148").EditControl()
            if edit.Exists(0, 0):
                return edit
            for name in ("File name:", "File name"):
                edit = dialog.EditControl(Name=name)
                if edit.Exists(0, 0):
                    return edit
            return None

        filename = wait_for("the file name field", find_filename)
        filename.SetFocus()
        handle = filename.NativeWindowHandle
        assert handle, f"The file name field in {title!r} has no edit window"
        # The shell dialog can keep its original filename after UIA SetValue.
        # Typing into its native edit sends the change notifications it needs.
        self.api.SendMessage(handle, 0x00B1, 0, -1)  # EM_SETSEL: select all
        for code_unit in memoryview(str(path).encode("utf-16-le")).cast("H"):
            self.api.SendMessage(handle, 0x0102, code_unit, 1)  # WM_CHAR
        value = filename.GetValuePattern()
        assert value.Value == str(path), f"Unexpected file name in {title!r}: {value.Value!r}"
        confirm = dialog.ButtonControl(AutomationId="1")  # IDOK for Open and Save
        wait_for(f"enabled confirmation button in {title!r}",
                 lambda: confirm.Exists(0, 0) and confirm.IsEnabled)
        print(f"Confirm {title!r} through {confirm.Name!r} for {value.Value!r}", flush=True)
        assert confirm.GetInvokePattern().Invoke(), f"Could not confirm {title!r}"
        try:
            wait_for(f"{title!r} to close", lambda: not dialog.Exists(0, 0), timeout=10)
        except RuntimeError:
            for node in self.nodes(dialog):
                if self.visible(node) and node.Name:
                    print(f"  {self.role(node)} | {node.Name}", flush=True)
            raise


class Ubuntu:
    def __init__(self):
        import pyatspi

        self.api = pyatspi
        self.desktop = pyatspi.Registry.getDesktop(0)
        self.last_activation = 0.0

    def window(self, pid):
        window = next(
            (node for app in self.desktop if app is not None and app.get_process_id() == pid
             for node in app if node is not None and node.getRoleName() == "frame"),
            None,
        )
        if window is None and time.monotonic() - self.last_activation >= 2.0:
            # Activate after the native event loop starts listening on the session bus.
            for enabled in ("false", "true"):
                subprocess.run([
                    "dbus-send", "--session", "--print-reply", "--dest=org.a11y.Bus",
                    "/org/a11y/bus", "org.freedesktop.DBus.Properties.Set",
                    "string:org.a11y.Status", "string:IsEnabled", f"variant:boolean:{enabled}",
                ], check=True, stdout=subprocess.DEVNULL)
            self.last_activation = time.monotonic()
        return window

    def nodes(self, root):
        yield root
        for node in root:
            if node is not None:
                yield from self.nodes(node)

    def name(self, node):
        return node.name

    def role(self, node):
        return node.getRoleName().replace(" ", "")

    def visible(self, node):
        return node.getState().contains(self.api.STATE_SHOWING)

    def click(self, node):
        rect = node.queryComponent().getExtents(self.api.DESKTOP_COORDS)
        self.input("mousemove", rect.x + rect.width // 2, rect.y + rect.height // 2, "click", 1)

    choose = click

    def number(self, node, value):
        self.click(node)
        self.input("key", "ctrl+a")
        self.input("type", str(value))
        self.input("key", "Return")

    def file_dialog(self, title, path):
        def find_window():
            result = subprocess.run(
                ["xdotool", "search", "--onlyvisible", "--name", f"^{re.escape(title)}$"],
                capture_output=True, text=True, check=False,
            )
            return result.stdout.strip().splitlines()

        window = wait_for(title, find_window)[-1]
        self.input("windowactivate", "--sync", window)
        if title == "Open balance":
            self.input("key", "ctrl+l")
        self.input("key", "ctrl+a")
        self.input("type", str(path))
        self.input("key", "Return")

    @staticmethod
    def input(*args):
        subprocess.run(["xdotool", *map(str, args)], check=True)
        time.sleep(0.15)


class Workflow:
    def __init__(self, desktop, process):
        self.desktop = desktop
        self.window = wait_for(TITLE, lambda: desktop.window(process.pid))

    def find(self, label, role=None):
        def match():
            matches = [
                node for node in self.desktop.nodes(self.window)
                if self.desktop.name(node) == label
                and (role is None or self.desktop.role(node) == role)
                and self.desktop.visible(node)
            ]
            # Popup entries are added after the controls under the popup.
            return matches[-1] if matches else None

        try:
            return wait_for(f"{label!r} ({role or 'any role'})", match)
        except RuntimeError:
            print("Visible controls:", flush=True)
            for node in self.desktop.nodes(self.window):
                if self.desktop.visible(node) and self.desktop.name(node):
                    print(f"  {self.desktop.role(node)} | {self.desktop.name(node)}", flush=True)
            raise

    def click(self, label, role=None):
        print(f"Click {label}", flush=True)
        self.desktop.click(self.find(label, role))
        time.sleep(0.2)

    def select(self, combo, option):
        self.click(combo, "combobox")
        print(f"Choose {option}", flush=True)
        self.desktop.choose(self.find(option))
        time.sleep(0.2)

    def save_to(self, button, title, path):
        self.click(button)
        self.desktop.file_dialog(title, path)
        try:
            wait_for(path.name, path.is_file)
        except RuntimeError:
            for node in self.desktop.nodes(self.window):
                name = self.desktop.name(node)
                if name.startswith(("Exported ", "Export failed", "Saved ", "Save failed")):
                    print(name, flush=True)
            raise


def check_exports(report):
    with (report / "balances.csv").open(newline="", encoding="utf-8") as file:
        rows = list(csv.DictReader(file))
    flows = {(row["name"], row["quantity"]): row for row in rows if row["type"] == "flow"}
    for flow in ["Flow 1", "Flow 2"]:
        assert float(flows[flow, "Mass"]["value"]) == 3600.0, flows
    feed = flows["Flow 1", "Energy"]
    product = flows["Flow 2", "Energy"]
    assert feed["origin"] == "Temperature-pressure flash", feed
    assert feed["model"] == "GERG-2008" and feed["energy_reference"], feed
    energy = float(feed["value"])
    assert math.isfinite(energy) and energy != 0.0
    assert math.isclose(energy, float(product["value"]), rel_tol=1e-12), flows
    for document, rate in [("mass.svg", "3600"), ("energy.svg", "Flow 1")]:
        root = ET.parse(report / document).getroot()
        assert root.tag.endswith("}svg")
        assert rate in " ".join(root.itertext())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("launcher", type=Path)
    parser.add_argument("report", type=Path)
    args = parser.parse_args()
    report_root = args.report.resolve()
    report_root.mkdir(parents=True, exist_ok=True)
    report = Path(tempfile.mkdtemp(prefix="ui-", dir=report_root))
    launcher = args.launcher.resolve()
    desktop = Windows() if os.name == "nt" else Ubuntu()
    example = report_root / "example.balance.json"
    assert example.is_file(), f"Missing packaged self-test example at {example}"
    with (report / "native.log").open("w", encoding="utf-8") as log:
        process = subprocess.Popen([launcher, example], cwd=report, stdout=log, stderr=log)
        try:
            ui = Workflow(desktop, process)
            ui.find(example.name)
            ui.click("Help")
            desktop.choose(ui.find("Quick start"))
            ui.find("Open Basic balance")
            ui.find("Draw a new balance")
            ui.click("Close guide")
            ui.click("New")
            ui.find("Untitled balance")

            for kind in ["source", "process block", "sink"]:
                ui.click(f"Add {kind}")
                ui.find("Block name")
            ui.click("Track energy", "checkbox")
            ui.find("Material energy reference")
            ui.click("Process properties…")
            ui.click("Select a process package")
            ui.select("Model", "GERG-2008")
            ui.click("Components")
            ui.click("methane", "checkbox")
            ui.click("Close window")

            ui.select("From", "Source 1 · #1")
            ui.select("To", "Process block 2 · #2")
            ui.click("Add material flow")
            ui.select("Mass", "Fixed rate")
            desktop.number(ui.find("Mass rate", "spinner" if os.name == "nt" else "spinbutton"), 3600)
            ui.select("Energy", "From stream state")
            for label in ["Set temperature", "Set absolute pressure", "Use pure component"]:
                ui.click(label)
            ui.click("Use this energy reference")

            ui.select("From", "Process block 2 · #2")
            ui.select("To", "Sink 3 · #3")
            ui.click("Add material flow")
            ui.select("Mass", "Remainder")
            ui.select("Energy", "Remainder")
            ui.click("Balance Table")
            for quantity in ["mass", "energy"]:
                ui.find(f"Overall {quantity} · Closed")

            ui.save_to("Export CSV…", "Export CSV", report / "balances.csv")
            for quantity in ["Mass", "Energy"]:
                ui.click(f"{quantity} Sankey")
                ui.save_to("Export SVG…", "Export SVG", report / f"{quantity.lower()}.svg")
            check_exports(report)

            project = report / "smoke project.blockflow"
            ui.save_to("Save", "Save balance", project)
            ui.click("New")
            ui.find("Untitled balance")
            ui.click("Open…")
            desktop.file_dialog("Open balance", project)
            ui.find(project.name)
            ui.click("Balance Table")
            ui.find("Overall energy · Closed")

            legacy = report / "version-seven.blockflow"
            legacy_bytes = example.read_bytes().replace(b'"format_version": 8', b'"format_version": 7')
            assert json.loads(legacy_bytes)["format_version"] == 7
            legacy.write_bytes(legacy_bytes)
            ui.click("Open…")
            desktop.file_dialog("Open balance", legacy)
            ui.find("Opened format 7. Saving updates this file to format 8.")
            copy = report / "version-eight-copy.blockflow"
            ui.save_to("Save as copy…", "Save balance copy", copy)
            assert legacy.read_bytes() == legacy_bytes
            assert json.loads(copy.read_bytes())["format_version"] == 8
        finally:
            process.terminate()
            process.wait(timeout=10)

    # Document opening by launcher is independent of the app's Open command.
    process = subprocess.Popen([launcher, project], cwd=report)
    try:
        ui = Workflow(desktop, process)
        ui.find(project.name)
        ui.click("Balance Table")
        ui.find("Overall energy · Closed")
    finally:
        process.terminate()
        process.wait(timeout=10)
    (report / "ui-status.txt").write_text(
        "Passed offline Quick start, New → Draw → Balance → Export → Save → Open, "
        "and Save as copy in the packaged app.\n",
        encoding="utf-8",
    )


if __name__ == "__main__":
    main()
