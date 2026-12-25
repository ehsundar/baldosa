#!/usr/bin/env python3
"""PreToolUse hook on Bash: in the main folder, commit files by name.

Several sessions work in the main folder at once, so `git add -A` and `git commit -a` take along what another
one has not finished (it happened on 2026-12-24, commit 291382b). In a worktree everything belongs to the one
session, so there it is allowed. This stops a slip, not somebody who wants to get around it.
"""

import json
import os
import re
import shlex
import subprocess
import sys

# Options of git and of git commit that take the next word as their value.
GIT_VALUES = {"-c", "--git-dir", "--work-tree", "--namespace"}
COMMIT_VALUES = {"-m", "-F", "-C", "-c", "-t", "--message", "--file", "--author", "--date", "--template", "--trailer", "--cleanup"}


PROJECT = os.environ.get("CLAUDE_PROJECT_DIR") or os.path.dirname(os.path.abspath(__file__))


def commands(text):
    """The simple commands in a shell text, as lists of words, without the contents of here-documents."""
    text = re.sub(r"<<-?\s*(['\"]?)(\w+)\1([^\n]*)\n.*?\n\s*\2(?=\n|\)|$)", r"\3", text, flags=re.S)
    text = text.replace("\\\n", " ")
    lexer = shlex.shlex(text.replace("\n", " ; "), posix=True, punctuation_chars=";&|()")
    lexer.whitespace_split = True
    lexer.commenters = ""
    words = []
    try:
        for token in lexer:
            if set(token) <= set(";&|()"):
                yield words
                words = []
            else:
                words.append(token)
    except ValueError:  # quotes that do not close here: judge what was read
        pass
    yield words


def sweeping(words):
    """Why a git command takes everything along, or None."""
    sub, args = words[0], words[1:]
    if sub == "add":
        if "-n" in args or "--dry-run" in args:
            return None
        everything = [a for a in args if a in (".", "./", ":/", "*")]
        flags = [a for a in args if a in ("--all", "--update") or re.fullmatch(r"-[a-zA-Z]*[Au][a-zA-Z]*", a)]
        named = [a for a in args if not a.startswith("-") and a not in everything]
        # `git add -A mosaic/docs` names what it takes.
        if everything or flags and not named:
            return f"git add {(everything + flags)[0]}"
    if sub == "commit":
        skip = False
        for a in args:
            if skip:
                skip = False
            elif a == "--":
                return None
            elif a in COMMIT_VALUES:
                skip = True
            elif a == "--all":
                return "git commit --all"
            elif re.fullmatch(r"-[a-zA-Z]+", a):
                # -am "text": letters up to the first that takes a value
                letters = re.split(r"[mFCct]", a[1:], maxsplit=1)
                if "a" in letters[0]:
                    return f"git commit {a}"
                skip = len(letters) > 1 and letters[1] == ""
    return None


def folder(cwd):
    """(its .git, the repository's .git, whether cwd is below the top), or None outside a repository."""
    done = subprocess.run(
        ["git", "-C", cwd, "rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir", "--show-prefix"],
        capture_output=True, text=True,
    )
    return (*done.stdout.split("\n")[:2], done.stdout.split("\n")[2] != "") if done.returncode == 0 else None


def in_main_folder(cwd, what):
    """Only this repository's main folder: other repositories have rules of their own."""
    here, ours = folder(cwd), folder(PROJECT)
    if not here or not ours or here[1] != ours[1] or here[0] != here[1]:
        return False
    # `cd mosaic/docs && git add .` names what it takes, as `git add mosaic/docs` does.
    return not (here[2] and what in ("git add .", "git add ./", "git add *"))


def verdict(command, cwd):
    for words in commands(command):
        while words and re.fullmatch(r"\w+=.*", words[0], flags=re.S):
            words = words[1:]
        if len(words) > 1 and words[0] == "cd":
            cwd = os.path.join(cwd, os.path.expanduser(words[1]))
            continue
        if not words or words[0] != "git":
            continue
        words, where = words[1:], cwd
        while words and words[0].startswith("-"):
            if words[0] == "-C" and len(words) > 1:
                where = os.path.join(where, os.path.expanduser(words[1]))
            words = words[2:] if words[0] == "-C" or words[0] in GIT_VALUES else words[1:]
        what = sweeping(words) if words else None
        if what and in_main_folder(where, what):
            return what
    return None


if __name__ == "__main__":
    event = json.load(sys.stdin)
    what = verdict(event.get("tool_input", {}).get("command", ""), event.get("cwd") or os.getcwd())
    if what:
        print(
            f"`{what}` is off in the main folder: another session may have unfinished files here. "
            "Look at `git status`, then add the files you changed by name.",
            file=sys.stderr,
        )
        sys.exit(2)
