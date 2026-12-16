"""Check the approved A2 budget registry against immutable reference budgets."""
import hashlib
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PATH = ROOT / "validation/tolerances.json"


def main():
    registry = json.loads(PATH.read_text(encoding="utf-8"))
    assert registry["status"] == "approved for the listed fixed reference sets"
    registered = [
        path
        for row in registry["reference_sets"]
        for path in (row["fixture"], *row.get("source_extracts", []))
    ]
    assert len(registered) == len(set(registered)), "duplicate registry paths"
    # Each JSON file in these directories is a reference or its source extract.
    committed = sorted(
        fixture.relative_to(ROOT).as_posix()
        for directory in ("validation/fixtures", "validation/eos-cg", "validation/refrigerants")
        for fixture in (ROOT / directory).glob("*.json")
    )
    assert sorted(registered) == committed, ("unregistered or missing fixtures", sorted(set(committed) ^ set(registered)))
    for row in registry["reference_sets"]:
        fixture = json.loads((ROOT / row["fixture"]).read_text(encoding="utf-8"))
        for source in row.get("source_extracts", []):
            digest = hashlib.sha256((ROOT / source).read_bytes()).hexdigest()
            assert digest == fixture["inputs_sha256"][source], source
        if row["budget_key"] is None:
            # The fixture declares no budget; the registered one lives in the
            # named Rust test, which must exist and still name the fixture.
            source, function = row["budget_source"].split("::")
            text = (ROOT / source).read_text(encoding="utf-8")
            assert f"fn {function}(" in text, row["budget_source"]
            assert Path(row["fixture"]).name in text, (row["fixture"], source)
            assert "tolerances" not in fixture and "tolerance" not in fixture, row["fixture"]
            continue
        assert fixture[row["budget_key"]] == row["budgets"], row["fixture"]
    process = json.loads((ROOT / "validation/fixtures/process-v1.json").read_text(encoding="utf-8"))
    for name, digest in process["input_sha256"].items():
        assert hashlib.sha256((ROOT / name).read_bytes()).hexdigest() == digest, name
    assert {r["capability"] for r in registry["deferred"]} == {"critical-point/retrograde envelope continuation"}
    print(f"PASS: {len(registry['reference_sets'])} reference budgets and registered source extracts verified")


if __name__ == "__main__":
    main()
