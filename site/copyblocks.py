"""Rules for every block of commands a visitor can copy (site/check.py runs them; site/test_pages.py plants breaches).

A visitor pastes a block into a terminal: on a Mac that is an interactive zsh, which does not read `#` as a comment
(a comment line is "command not found"; a trailing comment becomes arguments to the command, and its brackets can be
read as glob patterns). And `install.sh` puts `invntr` in ~/.local/bin, which a fresh terminal does not have on its
PATH, and a child process cannot add it. So a shell block:
  - has no comment (what a line does goes beside the block, not in it);
  - has no <placeholder> (the shell reads < and > as redirections; a block must work as pasted);
  - after a line that runs install.sh, puts ~/.local/bin on the PATH before it runs `invntr`.
Every copy block in a built page says what it is: data-copy="shell" (commands) or "file" (a file's contents), so a new
block cannot slip past these rules unclassified. Fenced ```sh blocks in Markdown and text files follow the same rules.
"""
import html
import re

COMMENT = re.compile(r"(^|\s)#")
PLACEHOLDER = re.compile(r"<[^<>\n]+>")
INSTALL = re.compile(r"install\.sh\s*\|\s*(sh|bash)\b")
SETS_PATH = re.compile(r"""export\s+PATH=["']?\$HOME/\.local/bin:""")
RUNS_INVNTR = re.compile(r"(^|[\s;&|(])invntr(\s|$)")


def shell_problems(text):
    """What is wrong with one shell block, as it would be pasted."""
    out = []
    for n, line in enumerate(text.splitlines(), 1):
        if COMMENT.search(line):
            out.append(f"line {n} has a comment, which an interactive zsh runs as part of the command: {line.strip()[:80]!r}")
        if PLACEHOLDER.search(line):
            out.append(f"line {n} has a <placeholder>, which the shell reads as a redirection: {line.strip()[:80]!r}")
    installed = path_set = False
    for part in re.split(r"\n|&&|;", text):
        if INSTALL.search(part):
            installed, path_set = True, False
            continue
        if SETS_PATH.search(part):
            path_set = True
            continue
        if installed and not path_set and RUNS_INVNTR.search(part.strip()):
            out.append(f"runs invntr after install.sh without putting ~/.local/bin on the PATH first: {part.strip()[:80]!r}")
            break
    return out


def page_problems(text, name):
    """Every copy block of a built page: classified, and the shell ones held to the rules."""
    out = []
    for m in re.finditer(r"<(figure|pre)\b([^>]*)>", text):
        tag, attrs = m.group(1), m.group(2)
        if tag == "figure":
            end = text.find("</figure>", m.end())
            inner = text[m.end():end]
            if 'class="copy"' not in inner:
                continue
        else:
            if 'class="cmd"' not in attrs:
                continue
            end = text.find("</pre>", m.end())
            inner = text[m.end():end]
        kind = re.search(r'data-copy="([a-z]+)"', attrs)
        if not kind or kind.group(1) not in ("shell", "file"):
            out.append(f"{name}: a copy block that does not say whether it is commands or a file (data-copy): {inner[:80]!r}")
            continue
        if kind.group(1) == "shell":
            c = re.search(r"<code[^>]*>(.*?)</code>", inner, re.S)
            body = html.unescape(re.sub(r"<!--.*?-->|<[^>]+>", "", c.group(1) if c else ""))
            out += [f"{name}: {p}" for p in shell_problems(body)]
    return out


def markdown_problems(text, name):
    """Fenced ```sh / ```bash / ```shell blocks of a Markdown or text file."""
    out = []
    for m in re.finditer(r"^( *)```(sh|bash|shell|zsh)\n(.*?)^\1```", text, re.S | re.M):
        body = "\n".join(l[len(m.group(1)):] for l in m.group(3).splitlines())
        out += [f"{name}: {p}" for p in shell_problems(body)]
    return out
