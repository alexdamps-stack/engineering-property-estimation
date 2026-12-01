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

def focus(label, container=window):
    item = wait(lambda: find(container(), label), label)
    item.SetFocus()
    wait(lambda: automation.GetFocusedElement().CurrentName == label, f"keyboard focus on {label}")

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

focus(a_name, grid)
key(0x27)
wait(lambda: automation.GetFocusedElement().CurrentName == b_name, "Right arrow focuses stream B temperature")
pressure = "Stream B, Pressure, 50.0000 bar(a). Current result"
key(0x28)
wait(lambda: automation.GetFocusedElement().CurrentName == pressure, "Down arrow focuses stream B pressure")
print(f"UIA SetFocus, Right, Down | {a_name} -> {b_name} -> {pressure}")
copy = wait(lambda: find(window(), "Copy"), "Copy")
pattern(copy, 10000).QueryInterface(uia.IUIAutomationInvokePattern).Invoke()
wait(lambda: find(window(), "Stream table copied as tab-separated text."), "Copy confirmation")
print("Copy remains actionable through the native API.")
