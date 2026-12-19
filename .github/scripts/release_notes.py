#!/usr/bin/env python3
"""The release notes of one version, from CHANGELOG.md, in the form the update manifest carries
(docs/development/releasing.md, "Update manifest").

  release_notes.py [--json] <CHANGELOG.md> <version>
      Prints the notes of the section "## <version> - YYYY-MM-DD": plain UTF-8 text, one line per changelog item,
      each line starting with "• " (U+2022 and a space), lines separated by "\\n", no newline at the end. With
      --json it prints the same text as one JSON string, on one line and in ASCII, for a workflow output.

The section's Markdown becomes plain text: the lines of one item, wrapped lines and indented continuation
paragraphs alike, are joined with single spaces; backticks are dropped; a link [text](address) becomes its text. A
paragraph outside the list becomes a line of its own. The notes must fit in 16384 bytes and contain no control
characters. A missing or repeated section, a section without items, a control character or notes that are too long
exit non-zero with a "::error::" line on stderr.
Only the standard library is used.
"""

import json
import re
import sys

MAX_BYTES = 16384
BULLET = "\u2022 "

# A link or an image: [text](address) or ![text](address); the address may have a title after a space.
LINK = re.compile(r"!?\[([^\]]*)\]\([^)]*\)")
ITEM = re.compile(r"^[-*+] +")
# Control characters other than the "\n" between lines (tabs and other whitespace have become spaces by then),
# and U+FFFE and U+FFFF, which XML 1.0 does not allow.
UNUSABLE = re.compile("[\x00-\x09\x0b-\x1f\x7f-\x9f\ufffe\uffff]")
HEADING = "## "


class NotesError(Exception):
    pass


def section(changelog, version):
    """The lines under the dated heading of `version`, up to the next "## " heading."""
    heading = re.compile(r"^## " + re.escape(version) + r" - [0-9]{4}-[0-9]{2}-[0-9]{2}$")
    lines = changelog.split("\n")
    starts = [i for i, line in enumerate(lines) if heading.match(line)]
    if not starts:
        raise NotesError(f"CHANGELOG.md has no dated '## {version} - YYYY-MM-DD' entry")
    if len(starts) > 1:
        raise NotesError(f"CHANGELOG.md has {len(starts)} entries for {version}")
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


def notes(changelog, version):
    """The notes text of `version` from the text of CHANGELOG.md."""
    items = []
    current = None  # (the lines of the item or paragraph being read, whether it is a list item)
    after_blank = False
    for line in section(changelog, version):
        if not line.strip():
            after_blank = True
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
        raise NotesError(f"the CHANGELOG.md entry for {version} has no items")
    text = "\n".join(lines)
    bad = UNUSABLE.search(text)
    if bad:
        raise NotesError(f"the CHANGELOG.md entry for {version} contains the character U+{ord(bad.group()):04X}, "
                         "which plain text in the update manifest and the Mac update feed cannot carry")
    size = len(text.encode("utf-8"))
    if size > MAX_BYTES:
        raise NotesError(f"the notes of {version} are {size} bytes, more than the update manifest's {MAX_BYTES}; "
                         "shorten its CHANGELOG.md entry")
    return text


def main(argv):
    as_json = False
    if argv and argv[0] == "--json":
        as_json = True
        argv = argv[1:]
    if len(argv) != 2:
        print("usage: release_notes.py [--json] <CHANGELOG.md> <version>", file=sys.stderr)
        return 2
    path, version = argv
    try:
        with open(path, encoding="utf-8") as f:
            changelog = f.read()
        text = notes(changelog, version)
    except (OSError, UnicodeDecodeError, NotesError) as e:
        print(f"::error::{e}", file=sys.stderr, flush=True)
        return 1
    sys.stdout.write(json.dumps(text) if as_json else text)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
