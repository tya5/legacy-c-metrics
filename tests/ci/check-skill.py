#!/usr/bin/env python3
"""Check the agent Skill against the built `lcm` (ADR-050, FR-037).

usage: tests/ci/check-skill.py LCM_BINARY [SKILL_MD]

The `sh` code blocks of the Skill are the examples: one `lcm ...` command per line, and
an optional trailing `# exit N` for an expected exit code other than 0. A `python` code
block is a script of the Skill: it runs with the path of `lcm` as its argument.

(a) Every subcommand must be listed by `lcm --help`, every option must appear in that
    subcommand's `--help`, and a value of an option that has `[possible values: ...]`
    must be one of them. A difference fails the check.
(b) The examples and scripts run in order in a copy of tests/fixtures/skill (the fixed names
    build/compile_commands.json, lcm.sqlite, lcm.toml; build/firmware.elf is written here). Each must exit with its
    expected code; a script must exit 0 and print. A JSON output must be the FR-036 envelope, and the `result` must
    match the command's schema in schemas/ (a status `error` has a null `result` and
    an `error` with code, message and details).

Python 3 standard library only (the hosts have no JSON Schema package).
"""
import csv
import io
import json
import re
import shlex
import shutil
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DEFAULT_SKILL = ROOT / ".github/skills/legacy-c-metrics/SKILL.md"
FIXTURE = ROOT / "tests/fixtures/skill"
SCHEMAS = ROOT / "schemas"
RESULT_SCHEMA = {
    "analyze": "snapshot",
    "analyze --summary": "analyze-summary",
    "catalog": "catalog",
    "report": "report",
    "compare": "compare",
    "impact": "impact",
    "variables": "variables",
    "layout": "layout",
    "gate": "gate",
    "findings": "findings",
}
ENVELOPE_KEYS = {"lcm_output_version", "command", "status", "result", "diagnostics", "error"}
TIMEOUT_SECONDS = 600


class Failure(Exception):
    pass


class Example:
    def __init__(self, line_number, argv, expected_exit):
        self.line_number = line_number
        self.argv = argv
        self.expected_exit = expected_exit

    def __str__(self):
        return f"SKILL.md:{self.line_number}: {shlex.join(self.argv)}"


class Script:
    def __init__(self, line_number):
        self.line_number = line_number
        self.lines = []

    def __str__(self):
        return f"SKILL.md:{self.line_number}: python script"


def extract_examples(text):
    """The commands of the ```sh blocks and the ```python scripts, in order."""
    examples = []
    inside = False
    script = None
    for number, line in enumerate(text.splitlines(), start=1):
        stripped = line.strip()
        if script:
            if stripped == "```":
                script = None
            else:
                script.lines.append(line)
            continue
        if not inside:
            inside = stripped == "```sh"
            if stripped == "```python":
                script = Script(number)
                examples.append(script)
            continue
        if stripped == "```":
            inside = False
            continue
        if not stripped:
            continue
        expected = 0
        found = re.fullmatch(r"(.*?)\s+# exit (\d+)", stripped)
        if found:
            stripped, expected = found.group(1), int(found.group(2))
        argv = shlex.split(stripped)
        if len(argv) < 2 or argv[0] != "lcm":
            raise Failure(f"SKILL.md:{number}: a sh block line must be `lcm SUBCOMMAND ...`: {line!r}")
        examples.append(Example(number, argv, expected))
    if inside or script:
        raise Failure("SKILL.md: a sh code block is not closed")
    if not examples:
        raise Failure("SKILL.md: no sh or python code block")
    return examples


def run(argv, cwd):
    done = subprocess.run(
        argv,
        cwd=cwd,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        timeout=TIMEOUT_SECONDS,
    )
    return (
        done.returncode,
        done.stdout.decode("utf-8", errors="replace"),
        done.stderr.decode("utf-8", errors="replace"),
    )


# (a) help


class Help:
    def __init__(self, lcm, cwd):
        self.lcm = lcm
        self.cwd = cwd
        self.cache = {}

    def text(self, *words):
        if words not in self.cache:
            code, out, err = run([self.lcm, *words, "--help"], self.cwd)
            if code != 0:
                raise Failure(f"`lcm {' '.join(words)} --help` exited {code}: {err.strip()}")
            self.cache[words] = out
        return self.cache[words]

    def subcommands(self):
        names = []
        listing = False
        for line in self.text().splitlines():
            if line.strip() == "Commands:":
                listing = True
            elif listing and not line.strip():
                break
            elif listing:
                names.append(line.split()[0])
        return names

    def possible_values(self, subcommand, option):
        """The `[possible values: ...]` of the option's help entry, or None."""
        lines = self.text(subcommand).splitlines()
        entry = []
        collecting = False
        for line in lines:
            starts_entry = bool(re.match(r"\s+-", line))
            if starts_entry:
                collecting = re.search(rf"(?<![\w-]){re.escape(option)}(?![\w-])", line) is not None
            elif not line.strip():
                collecting = False
            if collecting:
                entry.append(line)
        found = re.search(r"\[possible values: ([^\]]*)\]", " ".join(entry))
        return [v.strip() for v in found.group(1).split(",")] if found else None


def check_against_help(help_, example):
    subcommand = example.argv[1]
    if subcommand not in help_.subcommands():
        raise Failure(f"{example}: `lcm {subcommand}` is not a subcommand of `lcm --help`")
    text = help_.text(subcommand)
    words = example.argv[2:]
    for index, word in enumerate(words):
        if not word.startswith("-") or word == "-":
            continue
        option, equals, value = word.partition("=")
        if not re.search(rf"(?<![\w-]){re.escape(option)}(?![\w-])", text):
            raise Failure(f"{example}: `{option}` is not in `lcm {subcommand} --help`")
        if not equals and index + 1 < len(words) and not words[index + 1].startswith("-"):
            value = words[index + 1]
        allowed = help_.possible_values(subcommand, option)
        if allowed is not None and value and value not in allowed:
            raise Failure(
                f"{example}: `{option} {value}` is not one of {allowed} in `lcm {subcommand} --help`"
            )


# (b) a minimal JSON Schema validator for the schemas of this repository


KEYWORDS = {
    "$schema", "$defs", "$ref", "title", "description", "type", "properties", "required",
    "additionalProperties", "items", "enum", "const", "anyOf", "oneOf", "minimum",
    "minItems", "maxItems", "format",
}


def is_type(value, name):
    if name == "null":
        return value is None
    if name == "boolean":
        return isinstance(value, bool)
    if name == "integer":
        return isinstance(value, int) and not isinstance(value, bool)
    if name == "number":
        return isinstance(value, (int, float)) and not isinstance(value, bool)
    if name == "string":
        return isinstance(value, str)
    if name == "array":
        return isinstance(value, list)
    if name == "object":
        return isinstance(value, dict)
    raise Failure(f"schema: unsupported type {name!r}")


def validate(value, schema, root, where, errors):
    """Append to `errors` every way `value` does not match `schema`."""
    unknown = set(schema) - KEYWORDS
    if unknown:
        # A keyword this validator does not know must not be skipped silently.
        raise Failure(f"schema at {where}: unsupported keyword {sorted(unknown)}")
    if "$ref" in schema:
        prefix = "#/$defs/"
        if not schema["$ref"].startswith(prefix):
            raise Failure(f"schema at {where}: unsupported $ref {schema['$ref']!r}")
        validate(value, root["$defs"][schema["$ref"][len(prefix):]], root, where, errors)
    if "type" in schema:
        names = schema["type"] if isinstance(schema["type"], list) else [schema["type"]]
        if not any(is_type(value, n) for n in names):
            errors.append(f"{where}: expected {names}, got {json.dumps(value)[:60]}")
            return
    if "const" in schema and value != schema["const"]:
        errors.append(f"{where}: expected {schema['const']!r}")
    if "enum" in schema and value not in schema["enum"]:
        errors.append(f"{where}: {value!r} is not one of {schema['enum']}")
    if "minimum" in schema and is_type(value, "number") and value < schema["minimum"]:
        errors.append(f"{where}: {value} is below {schema['minimum']}")
    for key in ("anyOf", "oneOf"):
        if key in schema:
            matching = 0
            for branch in schema[key]:
                branch_errors = []
                validate(value, branch, root, where, branch_errors)
                matching += not branch_errors
            if (key == "anyOf" and matching == 0) or (key == "oneOf" and matching != 1):
                errors.append(f"{where}: {matching} of the {key} branches match")
    if isinstance(value, dict):
        for name in schema.get("required", []):
            if name not in value:
                errors.append(f"{where}: missing {name!r}")
        properties = schema.get("properties", {})
        for name, item in value.items():
            if name in properties:
                validate(item, properties[name], root, f"{where}.{name}", errors)
            elif schema.get("additionalProperties") is False:
                errors.append(f"{where}: unexpected {name!r}")
            elif isinstance(schema.get("additionalProperties"), dict):
                validate(item, schema["additionalProperties"], root, f"{where}.{name}", errors)
    if isinstance(value, list):
        if "minItems" in schema and len(value) < schema["minItems"]:
            errors.append(f"{where}: fewer than {schema['minItems']} items")
        if "maxItems" in schema and len(value) > schema["maxItems"]:
            errors.append(f"{where}: more than {schema['maxItems']} items")
        if "items" in schema:
            for index, item in enumerate(value):
                validate(item, schema["items"], root, f"{where}[{index}]", errors)


def check_csv(example, command, options, out):
    """A table is a header and rows of the header's width. A `lcm report` table has one row
    for a group and a build profile, and the columns of each requested metric (ADR-113)."""
    rows = list(csv.reader(io.StringIO(out, newline="")))
    header = rows[0]
    if len(set(header)) != len(header):
        raise Failure(f"{example}: the CSV has a column twice")
    for row in rows[1:]:
        if len(row) != len(header):
            raise Failure(f"{example}: a CSV row has {len(row)} fields, the header {len(header)}")
    if command != "report":
        return
    if "build_profile_id" not in header or "metric_id" in header:
        raise Failure(f"{example}: a report table has build_profile_id and no metric_id column")
    for index, word in enumerate(options):
        if word == "--metric":
            for metric in options[index + 1].split(","):
                if not any(name == f"{metric}_availability" or
                           re.fullmatch(re.escape(metric) + r"_[A-Z]+_availability", name)
                           for name in header):
                    raise Failure(f"{example}: no columns of {metric} in the report table")


def check_output(example, code, out):
    command = example.argv[1]
    options = example.argv[2:]
    form = "json"
    for index, word in enumerate(options):
        if word == "--format" and index + 1 < len(options):
            form = options[index + 1]
        elif word.startswith("--format="):
            form = word.partition("=")[2]
    if form == "csv":
        if not out.strip():
            raise Failure(f"{example}: empty CSV")
        check_csv(example, command, options, out)
        return
    if form == "html":
        if not out.startswith("<!DOCTYPE html>"):
            raise Failure(f"{example}: the output is not an HTML document")
        return
    try:
        document = json.loads(out)
    except ValueError as error:
        raise Failure(f"{example}: stdout is not one JSON document ({error})") from None
    if form == "sarif":
        if not isinstance(document, dict) or document.get("version") != "2.1.0":
            raise Failure(f"{example}: the output is not a SARIF 2.1.0 log")
        return
    if not isinstance(document, dict) or set(document) != ENVELOPE_KEYS:
        raise Failure(f"{example}: not the envelope (keys {sorted(document) if isinstance(document, dict) else document})")
    if document["lcm_output_version"] != 1:
        raise Failure(f"{example}: lcm_output_version {document['lcm_output_version']!r}")
    if document["command"] != command:
        raise Failure(f"{example}: command {document['command']!r}")
    status = document["status"]
    if status not in ("complete", "partial", "error"):
        raise Failure(f"{example}: status {status!r}")
    # Exit 0 is complete or partial; 30 is also a result (`lcm gate`); the rest are errors.
    fits = code != 0 if status == "error" else code in (0, 30)
    if not fits:
        raise Failure(f"{example}: status {status!r} does not fit exit {code}")
    if status == "error":
        error = document["error"]
        if document["result"] is not None or not isinstance(error, dict):
            raise Failure(f"{example}: an error envelope has a null result and an error object")
        if set(error) != {"code", "message", "details"}:
            raise Failure(f"{example}: error keys {sorted(error)}")
        return
    if document["error"] is not None:
        raise Failure(f"{example}: error must be null unless status is error")
    form = "analyze --summary" if command == "analyze" and "--summary" in options else command
    schema = json.loads((SCHEMAS / f"{RESULT_SCHEMA[form]}.schema.json").read_text(encoding="utf-8"))
    errors = []
    validate(document["result"], schema, schema, "result", errors)
    if errors:
        raise Failure(f"{example}: result does not match schemas/{RESULT_SCHEMA[form]}.schema.json:\n  "
                      + "\n  ".join(errors[:10]))


def linked_image():
    """A linked 32-bit little-endian ELF executable with a 4-byte `.text` section: what
    `--artifact` reads (a header, the section headers and their names, ADR-079)."""
    names = b"\0.text\0.shstrtab\0"
    header_size, section_size = 52, 40
    text_at = header_size
    names_at = text_at + 4
    sections_at = (names_at + len(names) + 3) // 4 * 4
    header = b"\x7fELF\x01\x01\x01" + bytes(9) + struct.pack(
        "<HHIIIIIHHHHHH", 2, 40, 1, 0, 0, sections_at, 0, header_size, 0, 0, section_size, 3, 2
    )
    sections = bytes(section_size)
    # name, type (1: PROGBITS, 3: STRTAB), flags (2: ALLOC, 4: EXECINSTR), addr, offset, size
    for name, kind, flags, offset, size in ((1, 1, 6, text_at, 4), (7, 3, 0, names_at, len(names))):
        sections += struct.pack("<IIIIIIIIII", name, kind, flags, 0, offset, size, 0, 0, 1, 0)
    image = header + bytes(4) + names
    return image + bytes(sections_at - len(image)) + sections


def prepare_project(work):
    shutil.copytree(FIXTURE, work, dirs_exist_ok=True)
    (work / "README.md").unlink()
    build = work / "build"
    build.mkdir()
    (build / "firmware.elf").write_bytes(linked_image())
    # The compilation database of the project build; the directory is the host's path.
    entries = [
        {
            "directory": str(work),
            "file": f"src/{name}",
            "arguments": ["cc", "-c", f"src/{name}"],
        }
        for name in ("parser.c", "util.c")
    ]
    (build / "compile_commands.json").write_text(json.dumps(entries, indent=2), encoding="utf-8")


def run_script(script, lcm, work):
    path = work.parent / f"script-{script.line_number}.py"
    path.write_text("\n".join(script.lines) + "\n", encoding="utf-8")
    code, out, err = run([sys.executable, "-I", str(path), lcm], work)
    if code != 0 or not out.strip():
        raise Failure(f"{script}: exit {code}\nstdout: {out[:400]}\nstderr: {err[:400]}")
    print(out, end="")
    print(f"ok  exit 0  {script}")


def main(argv):
    if len(argv) not in (2, 3):
        print(__doc__, file=sys.stderr)
        return 2
    lcm = str(Path(argv[1]).resolve())
    skill = Path(argv[2]) if len(argv) == 3 else DEFAULT_SKILL
    try:
        examples = extract_examples(skill.read_text(encoding="utf-8"))
        with tempfile.TemporaryDirectory(prefix="lcm-skill-") as temporary:
            work = Path(temporary).resolve() / "project"
            work.mkdir()
            prepare_project(work)
            help_ = Help(lcm, work)
            for example in examples:
                if isinstance(example, Example):
                    check_against_help(help_, example)
            for example in examples:
                if isinstance(example, Script):
                    run_script(example, lcm, work)
                    continue
                code, out, err = run([lcm, *example.argv[1:]], work)
                if code != example.expected_exit:
                    raise Failure(
                        f"{example}: exit {code}, expected {example.expected_exit}\n"
                        f"stdout: {out[:400]}\nstderr: {err[:400]}"
                    )
                check_output(example, code, out)
                print(f"ok  exit {code}  {example}")
    except Failure as failure:
        print(f"check-skill: {failure}", file=sys.stderr)
        return 1
    print(f"check-skill: {len(examples)} examples")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
