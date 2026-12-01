import ctypes
import os
import sys
import time

from comtypes import COMError
from comtypes.client import CreateObject, GetModule

uia = GetModule("UIAutomationCore.dll")
automation = CreateObject(uia.CUIAutomation, interface=uia.IUIAutomation)
hwnd = int(sys.argv[1])
user32 = ctypes.windll.user32
user32.SetForegroundWindow.argtypes = [ctypes.c_void_p]
user32.SetForegroundWindow(hwnd)
true_condition = automation.CreateTrueCondition()

def wait(check, description):
    last_error = None
    for _ in range(120):
        try:
            result = check()
            if result:
                return result
        except (COMError, OSError) as exc:
            last_error = exc
        time.sleep(0.15)
    raise AssertionError(f"Timed out waiting for {description}. Last error: {last_error}")

def children(container):
    nodes = container.FindAll(2, true_condition)
    return [nodes.GetElement(i) for i in range(nodes.Length)]

def find(container, label):
    return container.FindFirst(4, automation.CreatePropertyCondition(30005, label))

def window():
    return automation.ElementFromHandle(hwnd)

def aria_role(item):
    return item.GetCurrentPropertyValue(30101)

def pattern(item, code):
    return item.GetCurrentPattern(code)

def key(code):
    user32.keybd_event(code, 0, 0, 0)
    user32.keybd_event(code, 0, 2, 0)

def report_focus():
    focused = automation.GetFocusedElement()
    print(f"foreground HWND={user32.GetForegroundWindow()} expected={hwnd} "
          f"focused UIA name={focused.CurrentName if focused else None!r}", flush=True)

def foreground():
    from ctypes import wintypes

    current = ctypes.windll.kernel32.GetCurrentThreadId()
    user32.GetForegroundWindow.restype = wintypes.HWND
    for func in (user32.SetForegroundWindow, user32.BringWindowToTop, user32.SetFocus, user32.SetActiveWindow):
        func.argtypes = [wintypes.HWND]
    user32.GetWindowThreadProcessId.argtypes = [wintypes.HWND, ctypes.c_void_p]
    user32.ShowWindow.argtypes = [wintypes.HWND, ctypes.c_int]
    user32.ShowWindow(hwnd, 9)
    user32.SetForegroundWindow(hwnd)
    if user32.GetForegroundWindow() != hwnd:
        key(0x12)
        user32.SetForegroundWindow(hwnd)
    app_thread = user32.GetWindowThreadProcessId(hwnd, None)
    if user32.AttachThreadInput(current, app_thread, True):
        try:
            user32.BringWindowToTop(hwnd)
            user32.SetForegroundWindow(hwnd)
            user32.SetActiveWindow(hwnd)
            user32.SetFocus(hwnd)
        finally:
            user32.AttachThreadInput(current, app_thread, False)
    report_focus()

def has_focus(label, container=window):
    item = find(container(), label)
    return bool(item and item.CurrentHasKeyboardFocus)

def focus(label, container=window):
    item = wait(lambda: find(container(), label), label)
    print(f"SetFocus on {label!r} | IsKeyboardFocusable={item.CurrentIsKeyboardFocusable}", flush=True)
    item.SetFocus()
    try:
        wait(lambda: has_focus(label, container), f"keyboard focus on {label}")
    except AssertionError:
        report_focus()
        raise

solve = wait(lambda: find(window(), "Solve (F5)"), "Solve (F5)")
pattern(solve, 10000).QueryInterface(uia.IUIAutomationInvokePattern).Invoke()
tab = wait(lambda: find(window(), "Stream table"), "Stream table")
toggle = pattern(tab, 10015)
invoke = pattern(tab, 10000)
if toggle:
    toggle.QueryInterface(uia.IUIAutomationTogglePattern).Toggle()
elif invoke:
    invoke.QueryInterface(uia.IUIAutomationInvokePattern).Invoke()
else:
    focus("Stream table")
    key(0x0D)

def grid():
    return find(window(), "Stream results")

table = wait(grid, "Stream results")
a_name = "Stream A, Temperature, 56.8500 °C. Current result"
b_name = "Stream B, Temperature, 76.8500 °C. Current result"
a = wait(lambda: find(grid(), a_name), a_name)
b = wait(lambda: find(grid(), b_name), b_name)
rows = children(grid())
header = children(rows[0])
temperature = children(rows[4])
assert table.CurrentControlType == 50028
assert aria_role(table) == "grid", repr(aria_role(table))
assert all(aria_role(row) == "row" for row in rows)
assert [n.CurrentName for n in header[:4]] == ["Quantity", "Units", "A", "B"]
assert [aria_role(n) for n in header[:4]] == ["columnheader"] * 4
assert [n.CurrentName for n in temperature[:4]] == ["Temperature", "°C", a_name, b_name]
assert aria_role(temperature[0]) == "rowheader"
assert [aria_role(n) for n in temperature[1:4]] == ["gridcell"] * 3
assert automation.CompareElements(a, temperature[2]) and automation.CompareElements(b, temperature[3])
print(f"UIA DataGrid {table.CurrentName!r} | ARIA grid | {len(rows)} rows x {len(header)} columns")
for col, node in [(2, a), (3, b)]:
    assert node.CurrentControlType == 50029
    print(f"row=4 column={col} | {aria_role(header[col])}={header[col].CurrentName!r} | {aria_role(temperature[0])}={temperature[0].CurrentName!r} | DataItem={node.CurrentName!r}")
for node in (table, a, b):
    patterns = {label: bool(pattern(node, code)) for label, code in
                (("Grid", 10006), ("GridItem", 10007), ("Table", 10012), ("TableItem", 10013))}
    label = node.GetCurrentPropertyValue(30018)
    print(f"{node.CurrentName} | patterns={patterns} | LabeledBy={label!r}")
    assert not any(patterns.values()) and not label

foreground()
copy = wait(lambda: find(window(), "Copy"), "Copy")
pattern(copy, 10000).QueryInterface(uia.IUIAutomationInvokePattern).Invoke()
wait(lambda: find(window(), "Stream table copied as tab-separated text."), "Copy confirmation")
print("Copy remains actionable through the native API.")

def directional_key(code):
    scan = user32.MapVirtualKeyW(code, 0)
    user32.keybd_event(code, scan, 1, 0)
    user32.keybd_event(code, scan, 3, 0)

print(f"UIA SetFocus on A temperature | IsKeyboardFocusable={a.CurrentIsKeyboardFocusable}")
a.SetFocus()
time.sleep(0.5)
print(f"After SetFocus | HasKeyboardFocus={has_focus(a_name, grid)}")
report_focus()

# Reach the roving result tab stop using Windows keyboard input from anywhere
# in the foreground application. UIA reports the focused datum after each arrow.
entry_name = children(rows[1])[2].CurrentName
for index in range(120):
    if has_focus(entry_name, grid):
        break
    key(0x09)
    time.sleep(0.12)
    if index < 12:
        report_focus()
else:
    raise AssertionError(f"Tab never reached {entry_name!r}")

for label in (
    children(rows[2])[2].CurrentName,
    children(rows[3])[2].CurrentName,
    a_name,
):
    directional_key(0x28)
    wait(lambda: has_focus(label, grid), f"Down arrow focuses {label}")
directional_key(0x27)
wait(lambda: has_focus(b_name, grid), "Right arrow focuses stream B temperature")
pressure = "Stream B, Pressure, 50.0000 bar(a). Current result"
directional_key(0x28)
wait(lambda: has_focus(pressure, grid), "Down arrow focuses stream B pressure")
print(f"Native Windows Tab, Down, Right, Down | {entry_name} -> {a_name} -> {b_name} -> {pressure}")

find(grid(), a_name).SetFocus()
time.sleep(0.5)
print(f"After direct UIA SetFocus from B pressure to A temperature | HasKeyboardFocus={has_focus(a_name, grid)}")
report_focus()
