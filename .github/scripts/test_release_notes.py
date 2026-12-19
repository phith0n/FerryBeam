#!/usr/bin/env python3
"""Tests of release_notes.py; standard library only. Run from anywhere:

  python3 .github/scripts/test_release_notes.py
"""

import json
import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import release_notes  # noqa: E402

SCRIPT = os.path.join(HERE, "release_notes.py")
CHANGELOG = os.path.join(HERE, "..", "..", "CHANGELOG.md")


def changelog(body, version="1.3.0"):
    return f"# Changelog\n\n## Unreleased\n\n- Not this.\n\n## {version} - 2026-12-20\n\n{body}\n## 1.2.0 - 2026-12-08\n\n- Nor this.\n"


class Notes(unittest.TestCase):
    def test_real_1_2_0(self):
        with open(CHANGELOG, encoding="utf-8") as f:
            text = release_notes.notes(f.read(), "1.2.0")
        lines = text.split("\n")
        self.assertEqual(len(lines), 8)
        for line in lines:
            self.assertTrue(line.startswith("\u2022 "), line)
            self.assertNotIn("  ", line)
            self.assertNotIn("`", line)
            self.assertEqual(line, line.strip())
        # Five wrapped lines and an indented continuation of two more, as one line.
        self.assertEqual(
            lines[0],
            "\u2022 FerryBeam tells you when a new version is out. On Windows and on a Mac, one click on \"Update\" "
            "installs it and reopens FerryBeam. On Android, \"Update\" downloads the new version inside FerryBeam and "
            "your phone then asks you to install it; the first time, it also asks you to allow FerryBeam to install "
            "apps. With the Windows version that needs no installing, \"Download\" gets the new version for you. On "
            "iPhone, \"Update\" opens FerryBeam in the App Store. To stop the reminders, turn off \"Check for updates "
            "automatically\" under Advanced settings. Earlier versions do not look for updates, so install this one "
            "yourself, as before.")
        self.assertEqual(lines[1], "\u2022 Web addresses in a message are now links: tap or click one to open it in "
                                   "your browser.")
        self.assertTrue(lines[7].startswith("\u2022 FerryBeam for Linux, for Ubuntu, Debian, Fedora"))
        self.assertFalse(text.endswith("\n"))
        # The next section is not included.
        self.assertNotIn("1.1.0", text)
        self.assertNotIn("JPEG", text)

    def test_backticks_and_links(self):
        text = release_notes.notes(changelog(
            "- Run `ferrybeam send` to send.\n"
            "- See [the help page](https://ferrybeam.com/help \"Help\") or ![a picture](a.png) for more.\n"
            "- A [link\n  across lines](https://example.com) and `code`.\n"), "1.3.0")
        self.assertEqual(text.split("\n"), [
            "\u2022 Run ferrybeam send to send.",
            "\u2022 See the help page or a picture for more.",
            "\u2022 A link across lines and code.",
        ])

    def test_continuation_paragraph_and_prose(self):
        text = release_notes.notes(changelog(
            "The first release.\n"
            "It does things.\n"
            "\n"
            "- One item\n"
            "wrapped lazily.\n"
            "\n"
            "  A second paragraph of the same item.\n"
            "* Another   item\twith spaces.\n"
            "\n"
            "Closing words.\n"), "1.3.0")
        self.assertEqual(text.split("\n"), [
            "\u2022 The first release. It does things.",
            "\u2022 One item wrapped lazily. A second paragraph of the same item.",
            "\u2022 Another item with spaces.",
            "\u2022 Closing words.",
        ])

    def test_non_ascii_and_markup_characters_pass_through(self):
        text = release_notes.notes(changelog("- Paste with ⌘V — <b>&amp; \"quotes\" ]]> 中文.\n"), "1.3.0")
        self.assertEqual(text, "\u2022 Paste with ⌘V — <b>&amp; \"quotes\" ]]> 中文.")

    def test_control_characters(self):
        with self.assertRaisesRegex(release_notes.NotesError, "U\\+0007"):
            release_notes.notes(changelog("- A bell \x07 here.\n"), "1.3.0")
        with self.assertRaisesRegex(release_notes.NotesError, "U\\+FFFF"):
            release_notes.notes(changelog("- Not XML \uffff.\n"), "1.3.0")
        # Whitespace control characters become spaces.
        self.assertEqual(release_notes.notes(changelog("- Tab\tand\x0cfeed.\n"), "1.3.0"), "\u2022 Tab and feed.")

    def test_missing_version(self):
        with self.assertRaisesRegex(release_notes.NotesError, "no dated '## 9.9.9 - YYYY-MM-DD' entry"):
            release_notes.notes(changelog("- Item.\n"), "9.9.9")
        # An undated heading does not count, nor does a version that only starts the same.
        with self.assertRaises(release_notes.NotesError):
            release_notes.notes("## 1.3.0\n\n- Item.\n", "1.3.0")
        with self.assertRaises(release_notes.NotesError):
            release_notes.notes(changelog("- Item.\n", version="1.3.00"), "1.3.0")
        # A dot in the version is not a wildcard.
        with self.assertRaises(release_notes.NotesError):
            release_notes.notes(changelog("- Item.\n", version="1x3x0"), "1.3.0")

    def test_repeated_version(self):
        with self.assertRaisesRegex(release_notes.NotesError, "2 entries"):
            release_notes.notes(changelog("- Item.\n") + "\n## 1.3.0 - 2026-12-21\n\n- Again.\n", "1.3.0")

    def test_no_items(self):
        with self.assertRaisesRegex(release_notes.NotesError, "has no items"):
            release_notes.notes(changelog("\n\n"), "1.3.0")
        with self.assertRaisesRegex(release_notes.NotesError, "has no items"):
            release_notes.notes(changelog("- ``\n"), "1.3.0")

    def test_size_limit(self):
        # One item of exactly the limit (the bullet is 4 bytes in UTF-8) passes; one byte more fails.
        fill = release_notes.MAX_BYTES - len("\u2022 ".encode("utf-8"))
        text = release_notes.notes(changelog("- " + "a" * fill + "\n"), "1.3.0")
        self.assertEqual(len(text.encode("utf-8")), release_notes.MAX_BYTES)
        with self.assertRaisesRegex(release_notes.NotesError, "16385 bytes"):
            release_notes.notes(changelog("- " + "a" * (fill + 1) + "\n"), "1.3.0")
        # Counted in bytes, not characters.
        with self.assertRaises(release_notes.NotesError):
            release_notes.notes(changelog("- " + "é" * (fill // 2 + 1) + "\n"), "1.3.0")


class Command(unittest.TestCase):
    def run_script(self, *args):
        return subprocess.run([sys.executable, SCRIPT, *args], capture_output=True, text=True, encoding="utf-8")

    def test_json_output(self):
        out = self.run_script("--json", CHANGELOG, "1.2.0")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertEqual(out.stdout.count("\n"), 0)
        self.assertTrue(out.stdout.isascii())
        with open(CHANGELOG, encoding="utf-8") as f:
            self.assertEqual(json.loads(out.stdout), release_notes.notes(f.read(), "1.2.0"))

    def test_text_output(self):
        out = self.run_script(CHANGELOG, "1.2.0")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertTrue(out.stdout.startswith("\u2022 FerryBeam tells you"))
        self.assertFalse(out.stdout.endswith("\n"))

    def test_failure(self):
        out = self.run_script("--json", CHANGELOG, "9.9.9")
        self.assertEqual(out.returncode, 1)
        self.assertEqual(out.stdout, "")
        self.assertTrue(out.stderr.startswith("::error::CHANGELOG.md has no dated '## 9.9.9"), out.stderr)
        with tempfile.TemporaryDirectory() as d:
            out = self.run_script(os.path.join(d, "missing.md"), "1.2.0")
            self.assertEqual(out.returncode, 1)
            self.assertTrue(out.stderr.startswith("::error::"), out.stderr)
        self.assertEqual(self.run_script(CHANGELOG).returncode, 2)


if __name__ == "__main__":
    unittest.main()
