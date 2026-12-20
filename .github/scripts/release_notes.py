#!/usr/bin/env python3
"""The release notes of one version in every language, from CHANGELOG.md and its translations, in the form the
update manifest carries (docs/development/releasing.md, "Update manifest").

  release_notes.py <CHANGELOG.md> <translations directory> <version>
      Prints {"en": "<notes>", "<language>": "<notes>", ...} on one line and in ASCII, for a workflow output. "en"
      comes from CHANGELOG.md, every other language from <language>.md in the directory (zh.md), which has the
      same form. A directory that does not exist means no translations.

The notes are those of the section "## <version> - YYYY-MM-DD": plain text, one line per changelog item, each line
starting with "• " (U+2022 and a space), lines separated by "\\n", no newline at the end. The section's Markdown
becomes plain text: the lines of one item, wrapped lines and indented continuation paragraphs alike, are joined with
single spaces; backticks are dropped; a link [text](address) becomes its text. A paragraph outside the list becomes
a line of its own. The group headings inside a section ("### New and improved", "### Fixed") are left out: the notes
are one list, in the order of the section. The notes of one language must fit in 16384 bytes and contain no control
characters.

A missing or repeated section, a section without items, a control character or notes that are too long exit non-zero
with a "::error::" line on stderr. Only a translation without the version's section, or with another number of items
than CHANGELOG.md, gets no more than a "::warning::" line: the first is left out, and the apps then show the English
notes.
Only the standard library is used.
"""

import json
import os
import re
import sys

MAX_BYTES = 16384
# The apps read at most 16 languages (MAX_NOTES_LANGUAGES in ferrybeam-api's update.rs).
MAX_LANGUAGES = 16
# The whole output is one environment variable of the publish job, which Linux limits to 128 KiB.
MAX_OUTPUT = 120000
LANGUAGE = re.compile(r"[a-z-]{2,8}")
BULLET = "\u2022 "

# A link or an image: [text](address) or ![text](address); the address may have a title after a space.
LINK = re.compile(r"!?\[([^\]]*)\]\([^)]*\)")
ITEM = re.compile(r"^[-*+] +")
# Control characters other than the "\n" between lines (tabs and other whitespace have become spaces by then),
# and U+FFFE and U+FFFF, which XML 1.0 does not allow.
UNUSABLE = re.compile("[\x00-\x09\x0b-\x1f\x7f-\x9f\ufffe\uffff]")
HEADING = "## "
# A group heading inside a version's section: "### Fixed".
GROUP = re.compile(r"^#{3,} ")


class NotesError(Exception):
    pass


class NoEntry(NotesError):
    pass


def section(changelog, version, name):
    """The lines under the dated heading of `version`, up to the next "## " heading."""
    heading = re.compile(r"^## " + re.escape(version) + r" - [0-9]{4}-[0-9]{2}-[0-9]{2}$")
    lines = changelog.split("\n")
    starts = [i for i, line in enumerate(lines) if heading.match(line)]
    if not starts:
        raise NoEntry(f"{name} has no dated '## {version} - YYYY-MM-DD' entry")
    if len(starts) > 1:
        raise NotesError(f"{name} has {len(starts)} entries for {version}")
    body = []
    for line in lines[starts[0] + 1:]:
        if line.startswith(HEADING):
            break
        body.append(line)
    return body


def plain(text):
    """One item's Markdown as one line of plain text."""
    text = LINK.sub(r"\1", text)
    text = text.replace("`", "")
    return " ".join(text.split())


def notes(changelog, version, name="CHANGELOG.md"):
    """The notes text of `version` from the text of CHANGELOG.md or a translation of it, `name` in messages."""
    items = []
    current = None  # (the lines of the item or paragraph being read, whether it is a list item)
    after_blank = False
    for line in section(changelog, version, name):
        if not line.strip():
            after_blank = True
            continue
        if GROUP.match(line):
            if current is not None:
                items.append(current[0])
            current = None
            after_blank = False
            continue
        marker = ITEM.match(line)
        if marker:
            if current is not None:
                items.append(current[0])
            current = ([line[marker.end():]], True)
        elif current is not None and (not after_blank or (current[1] and line[0] in " \t")):
            # A wrapped line, or an item's paragraph indented under it after a blank line.
            current[0].append(line)
        else:
            # A paragraph outside the list.
            if current is not None:
                items.append(current[0])
            current = ([line], False)
        after_blank = False
    if current is not None:
        items.append(current[0])
    lines = [plain(" ".join(parts)) for parts in items]
    lines = [BULLET + line for line in lines if line]
    if not lines:
        raise NotesError(f"the {name} entry for {version} has no items")
    text = "\n".join(lines)
    bad = UNUSABLE.search(text)
    if bad:
        raise NotesError(f"the {name} entry for {version} contains the character U+{ord(bad.group()):04X}, "
                         "which plain text in the update manifest and the Mac update feed cannot carry")
    size = len(text.encode("utf-8"))
    if size > MAX_BYTES:
        raise NotesError(f"the notes of {version} are {size} bytes, more than the update manifest's {MAX_BYTES}; "
                         f"shorten its {name} entry")
    return text


def read(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def all_notes(changelog_path, translations, version):
    """({language: notes text}, [warnings]) of `version`; English comes first."""
    result = {"en": notes(read(changelog_path), version)}
    warnings = []
    names = sorted(os.listdir(translations)) if os.path.isdir(translations) else []
    for name in names:
        language, extension = os.path.splitext(name)
        if extension != ".md":
            continue
        if not LANGUAGE.fullmatch(language) or language == "en":
            raise NotesError(f"{name} among the changelog translations is not named after a language other than "
                             "English, like zh.md")
        try:
            text = notes(read(os.path.join(translations, name)), version, name)
        except NoEntry as e:
            warnings.append(f"{e}: its readers get the English notes")
            continue
        items, english = text.count("\n") + 1, result["en"].count("\n") + 1
        if items != english:
            warnings.append(f"{name} has {items} items for {version}, CHANGELOG.md has {english}")
        result[language] = text
    if len(result) > MAX_LANGUAGES:
        raise NotesError(f"{len(result)} languages of release notes, the apps read at most {MAX_LANGUAGES}")
    return result, warnings


def main(argv):
    if len(argv) != 3:
        print("usage: release_notes.py <CHANGELOG.md> <translations directory> <version>", file=sys.stderr)
        return 2
    try:
        result, warnings = all_notes(*argv)
        output = json.dumps(result)
        if len(output) > MAX_OUTPUT:
            raise NotesError(f"the notes of {argv[2]} in all languages are {len(output)} bytes as JSON, more than "
                             f"the {MAX_OUTPUT} the release workflow can pass on; shorten them")
    except (OSError, UnicodeDecodeError, NotesError) as e:
        print(f"::error::{e}", file=sys.stderr, flush=True)
        return 1
    for warning in warnings:
        print(f"::warning::{warning}", file=sys.stderr, flush=True)
    sys.stdout.write(output)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
