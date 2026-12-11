#!/usr/bin/env python3
"""Count what an Invntr MCP session did, from the lab's telemetry file.

Usage:
    python3 tools/telemetry_summary.py <lab>/mcp_telemetry.jsonl [--json]

It prints the four failure counts of docs/mcp-telemetry.md, kept apart:

  1. discovery found nothing   registry searches that returned no record
  2. wrong candidate picked    NOT counted here: only a harness that knows the task can tell.
                               The per-instrument call counts below are what it compares with.
  3. not allowed               well-formed calls the lab refused (not admitted, edited since
                               admission, a blind review's scope or budget, outside the session's
                               allowlist); the allowlist's refusals are also counted on their own
  4. invalid input             calls whose arguments or inputs failed the checks

and, beside them, calls naming a tool or instrument the lab does not have, calls that ran and
failed, and the sizes of tool lists and schema-carrying replies (bytes are exact; tokens are an
estimate, bytes / 4 rounded up, as the kernel writes them).

Rows written by a kernel older than these counters (0.2.3 and before) have no "error_class"; they
are counted as "unclassified", never guessed.
"""
import json
import sys
from collections import Counter

CLASSES = [
    ("3_not_allowed", "3. not allowed (well-formed, refused)"),
    ("4_invalid_input", "4. invalid input"),
    ("unknown_target", "   named a tool or instrument the lab lacks"),
    ("execution_error", "   ran and failed"),
]


def summarize(rows):
    lists = [r for r in rows if r.get("event") == "tools_list"]
    calls = [r for r in rows if r.get("event") in ("tool_call", "tool_error")]
    errors = [r for r in calls if r.get("event") == "tool_error"]
    searches = [r for r in calls if r.get("tool") == "invntr_registry_search"]
    searched = [r for r in searches if r.get("event") == "tool_call" and "results" in r]
    by_class = Counter(r.get("error_class", "unclassified") for r in errors)
    by_reason = Counter((r.get("error_class", "unclassified"), r.get("reason", r.get("category", "?"))) for r in errors)
    runs = Counter((r.get("tool"), r.get("instrument")) for r in calls if r.get("instrument"))
    schema_replies = [r for r in calls if r.get("schemas")]

    def sizes(rs):
        b = [r["reply_bytes"] for r in rs if "reply_bytes" in r]
        return {"count": len(rs), "with_size": len(b), "min_bytes": min(b) if b else None,
                "max_bytes": max(b) if b else None, "total_bytes": sum(b),
                "est_tokens_total": sum(r.get("est_tokens", 0) for r in rs if "reply_bytes" in r)}

    return {
        "rows": len(rows),
        "tool_calls": len(calls),
        "errors": len(errors),
        "1_searches_with_no_result": sum(1 for r in searched if r["results"] == 0),
        "searches": len(searches),
        "searches_that_failed": sum(1 for r in searches if r.get("event") == "tool_error"),
        "2_wrong_candidate": "not counted by the server: compare calls_by_tool_and_instrument with the task's expected instrument",
        "3_not_allowed": by_class.get("not_allowed", 0),
        # Of those, calls outside the session's allowlist (`invntr mcp --allow=...`): the agent chose
        # an instrument this task may not use, as against one that is only not admitted yet.
        "3_not_allowed_outside_allowlist": sum(1 for r in errors if r.get("reason") == "outside_allowlist"),
        "4_invalid_input": by_class.get("invalid_input", 0),
        "unknown_target": by_class.get("unknown_target", 0),
        "execution_error": by_class.get("execution_error", 0),
        "unclassified": by_class.get("unclassified", 0),
        "errors_by_class_and_reason": {f"{c}/{r}": n for (c, r), n in sorted(by_reason.items())},
        "calls_by_tool_and_instrument": {f"{t} {i}": n for (t, i), n in sorted(runs.items())},
        "tools_list_replies": sizes(lists),
        "schema_carrying_tool_replies": sizes(schema_replies),
        "est_tokens_rule": "estimate: bytes / 4, rounded up; no tokenizer was run",
    }


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    if len(args) != 1:
        print(__doc__.strip(), file=sys.stderr)
        sys.exit(2)
    rows = []
    with open(args[0]) as fh:
        for n, line in enumerate(fh, 1):
            line = line.strip()
            if not line:
                continue
            try:
                rows.append(json.loads(line))
            except json.JSONDecodeError:
                print(f"line {n} is not JSON; skipped", file=sys.stderr)
    s = summarize(rows)
    if "--json" in sys.argv:
        print(json.dumps(s, indent=1))
        return
    print(f"{s['rows']} rows, {s['tool_calls']} tool calls, {s['errors']} errors")
    print(f"1. discovery found nothing: {s['1_searches_with_no_result']} of {s['searches']} registry searches"
          + (f" ({s['searches_that_failed']} searches failed)" if s["searches_that_failed"] else ""))
    print("2. wrong candidate picked: not counted here (needs a harness that knows the task)")
    for key, label in CLASSES:
        print(f"{label}: {s[key]}")
        if key == "3_not_allowed" and s["3_not_allowed_outside_allowlist"]:
            print(f"     of which outside the session's allowlist: {s['3_not_allowed_outside_allowlist']}")
    if s["unclassified"]:
        print(f"   unclassified (rows from an older kernel): {s['unclassified']}")
    for k, n in s["errors_by_class_and_reason"].items():
        print(f"     {k}: {n}")
    tl, sc = s["tools_list_replies"], s["schema_carrying_tool_replies"]
    print(f"tools/list replies: {tl['count']}, {tl['min_bytes']}-{tl['max_bytes']} bytes each, {tl['total_bytes']} in all (~{tl['est_tokens_total']} tokens, estimated)")
    print(f"tool replies carrying instrument schemas: {sc['count']}, {sc['total_bytes']} bytes in all (~{sc['est_tokens_total']} tokens, estimated)")
    print("calls by tool and instrument:")
    for k, n in s["calls_by_tool_and_instrument"].items():
        print(f"  {k}: {n}")


if __name__ == "__main__":
    main()
