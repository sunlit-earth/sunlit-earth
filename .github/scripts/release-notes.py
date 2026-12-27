"""Prints the notes of a release, made from its section in the changelog.

Usage: release-notes.py <changelog> <version> <repository URL>
"""

import re
import sys
from pathlib import Path

HEADING = re.compile(r"^## \[([^\]]+)\].*$", re.MULTILINE)
LINK_DEFINITION = re.compile(r"^\[[^\]]+\]: ", re.MULTILINE)


def release_notes(changelog, version, repo_url):
    headings = list(HEADING.finditer(changelog))
    index = next((i for i, h in enumerate(headings) if h[1] == version), None)
    if index is None:
        sys.exit(f"the changelog has no section for {version}")
    older = headings[index + 1] if index + 1 < len(headings) else None
    section = changelog[headings[index].end() : older.start() if older else None]
    links = LINK_DEFINITION.search(section)
    changes = section[: links.start() if links else None].strip()
    if not changes:
        sys.exit(f"the changelog's section for {version} is empty")
    notes = f"## What's Changed\n\n{changes}\n"
    if older:
        notes += f"\n**Full Changelog**: {repo_url}/compare/v{older[1]}...v{version}\n"
    return notes


if __name__ == "__main__":
    path, version, repo_url = sys.argv[1:]
    text = Path(path).read_text(encoding="utf-8")
    sys.stdout.reconfigure(encoding="utf-8", newline="\n")
    sys.stdout.write(release_notes(text, version, repo_url))
