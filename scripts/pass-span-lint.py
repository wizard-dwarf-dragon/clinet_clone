#!/usr/bin/env python3
"""Refuse a second open `pass_span` on the same render pass (a wgpu validation error on Vulkan).

bevy's `DiagnosticsRecorder::pass_span` is a timestamp pair plus a pipeline-statistics query, and
wgpu allows one statistics query active at a time: a second `pass_span` on a pass whose span is
still open is a validation error on backends with `PIPELINE_STATISTICS_QUERY`, which in wgpu 27 is
Vulkan alone (Metal lacks it; wgpu-hal's DX12 arm has the line commented out). On Metal and DX12
the nesting is a silent no-op, so no macOS build, test or run sees it.

The shape it refuses, per function: a span opened on pass `P` through the rendering interface
(`record_diagnostics_pass_span_*(…, &mut P, …)`) while an earlier one on `P` has not been ended
(`pass_span_guard_end_*(g, &mut P)`). Timestamp-only spans (`time_span`) nest fine and are not
looked at. Lexical, per file, reset at every `fn`: a span never outlives its function. It fails if
the game opens no span at all, since then it is looking for the wrong names.

Usage:  scripts/pass-span-lint.py [path …]      (default: every crates/**/*.rs)
Exit:   0 clean, 1 findings.
"""

from __future__ import annotations

import pathlib
import re
import sys

EVENT = re.compile(
    r"(?P<fn>\bfn\s+\w+)"
    r"|(?:\blet\s+(?:mut\s+)?(?P<guard>\w+)\s*=\s*[^;{}()]*?)?"
    r"(?P<open>\brecord_diagnostics_pass_span_\w+|\.pass_span)\s*(?:::<[^(]*>)?\(\s*(?P<args>[^;]*)"
    r"|(?P<end>\bpass_span_guard_end_\w+)\s*(?:::<[^(]*>)?\(\s*(?P<ended>\w+)"
)
PASS = re.compile(r"&mut\s+(\w+)")


def lint(path: pathlib.Path) -> tuple[list[str], int]:
    """The findings in one file, and how many spans it opens."""
    findings: list[str] = []
    spans = 0
    open_spans: list[tuple[str, str, int]] = []  # (guard, pass, line)
    text = re.sub(r"//[^\n]*", "", path.read_text(encoding="utf-8"))
    for m in EVENT.finditer(text):
        if m.group("fn"):
            open_spans.clear()
        elif m.group("end"):
            open_spans = [s for s in open_spans if s[0] != m.group("ended")]
        else:
            spans += 1
            on = PASS.search(m.group("args"))
            pass_name = on.group(1) if on else "?"
            lineno = text.count("\n", 0, m.start("open")) + 1
            for outer_guard, outer_pass, outer_line in open_spans:
                if outer_pass == pass_name:
                    findings.append(
                        f"{path}:{lineno}: a second pass span on `{pass_name}` while "
                        f"`{outer_guard}` (line {outer_line}) is still open — one "
                        f"pipeline-statistics query at a time"
                    )
            open_spans.append((m.group("guard") or "_", pass_name, lineno))
    return findings, spans


def main() -> int:
    args = [pathlib.Path(a) for a in sys.argv[1:]] or [pathlib.Path("crates")]
    files: list[pathlib.Path] = []
    for a in args:
        files.extend(sorted(a.rglob("*.rs")) if a.is_dir() else [a])
    # The interface and its adapter define the calls; only their users open spans.
    files = [p for p in files if "view/visual" not in p.as_posix()]
    results = [lint(p) for p in files]
    findings = [f for found, _ in results for f in found]
    spans = sum(n for _, n in results)
    if not sys.argv[1:] and spans == 0:
        findings.append("no pass span found in the game: the lint looks for the wrong names")
    for f in findings:
        print(f)
    print(f"pass-span-lint: {'clean' if not findings else f'{len(findings)} finding(s)'} — "
          f"{spans} span(s) in {len(files)} file(s)")
    return 1 if findings else 0


if __name__ == "__main__":
    sys.exit(main())
