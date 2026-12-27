"""Tests of tests/ci/check-skill.py itself: the check must fail on a wrong Skill.

usage: LCM_BINARY=target/debug/lcm python3 -m unittest discover -s tests/ci -p 'test_check_skill.py'
"""
import importlib.util
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

CI = Path(__file__).resolve().parent
SKILL = CI.parents[1] / ".github/skills/legacy-c-metrics/SKILL.md"

spec = importlib.util.spec_from_file_location("check_skill", CI / "check-skill.py")
check_skill = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check_skill)


def lcm_binary():
    path = os.environ.get("LCM_BINARY")
    if not path:
        raise RuntimeError("set LCM_BINARY to the built lcm")
    return path


def check(skill_text):
    """Run the checker on a Skill text: (exit code, stderr)."""
    with tempfile.TemporaryDirectory(prefix="lcm-skill-test-") as temporary:
        skill = Path(temporary) / "SKILL.md"
        skill.write_text(skill_text, encoding="utf-8")
        done = subprocess.run(
            [sys.executable, "-I", str(CI / "check-skill.py"), lcm_binary(), str(skill)],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            stdin=subprocess.DEVNULL,
            timeout=900,
        )
        return done.returncode, done.stderr.decode("utf-8", errors="replace")


class SkillChecker(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.skill = SKILL.read_text(encoding="utf-8")

    def assert_fails(self, skill_text, message):
        code, stderr = check(skill_text)
        self.assertEqual(code, 1, stderr)
        self.assertIn(message, stderr)

    def replaced(self, old, new):
        self.assertIn(old, self.skill, "the Skill no longer has the text this test replaces")
        return self.skill.replace(old, new, 1)

    def test_a_wrong_option_fails(self):
        self.assert_fails(
            self.replaced("--require-complete\n", "--require-everything\n"),
            "`--require-everything` is not in `lcm analyze --help`",
        )

    def test_a_wrong_subcommand_fails(self):
        self.assert_fails(
            self.replaced("lcm catalog\n", "lcm catalogue\n"),
            "`lcm catalogue` is not a subcommand",
        )

    def test_a_wrong_option_value_fails(self):
        self.assert_fails(
            self.replaced("--format csv\n", "--format xml\n"),
            "`--format xml` is not one of",
        )

    def test_a_wrong_exit_code_fails(self):
        self.assert_fails(
            self.replaced(" # exit 30\n", "\n"),
            "exit 30, expected 0",
        )

    def test_a_line_that_is_not_an_lcm_command_fails(self):
        self.assert_fails(
            self.replaced("lcm catalog\n", "grep catalog lcm.toml\n"),
            "a sh block line must be `lcm SUBCOMMAND",
        )


class SchemaValidator(unittest.TestCase):
    def errors(self, value, schema):
        found = []
        check_skill.validate(value, schema, schema, "result", found)
        return found

    def test_a_missing_required_property_and_a_wrong_type_are_reported(self):
        schema = {
            "type": "object",
            "required": ["a", "b"],
            "properties": {"a": {"type": "integer"}, "b": {"type": ["string", "null"]}},
        }
        self.assertEqual(self.errors({"a": 1, "b": None}, schema), [])
        self.assertEqual(len(self.errors({"a": "1"}, schema)), 2)

    def test_a_keyword_the_validator_does_not_know_is_an_error(self):
        with self.assertRaises(check_skill.Failure):
            self.errors(1, {"type": "integer", "multipleOf": 2})


if __name__ == "__main__":
    unittest.main()
