"""Check shared A1 manifest fixtures with jsonschema (development only)."""
import json
from pathlib import Path

from jsonschema import Draft202012Validator

ROOT = Path(__file__).resolve().parents[1]


def read(path):
    return json.loads((ROOT / path).read_bytes())


def main():
    schema = read("docs/plugin.schema.json")
    Draft202012Validator.check_schema(schema)
    validator = Draft202012Validator(schema)
    manifests = [path for folder in ("plugins", "examples")
                 for path in (ROOT / folder).glob("*/plugin.json")]
    for path in manifests:
        validator.validate(read(path))
    cases = read("src/plugins/fixtures/invalid.json")
    for case in cases:
        data = read("examples/uppercase/plugin.json")
        target = data
        *parents, key = case["path"].split(".")
        for part in parents:
            target = target[int(part) if part.isdigit() else part]
        target[key] = case["value"]
        if validator.is_valid(data):
            raise ValueError(f"Accepted invalid manifest: {case}")
    print(f"{len(manifests)} valid, {len(cases)} invalid manifests checked")


if __name__ == "__main__":
    main()
