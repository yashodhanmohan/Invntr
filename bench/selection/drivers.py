"""Drivers for bench/selection/run.py: who decides the next tool call.

The interface is small:

    driver.begin(prompt, tools)     the user's prompt and the server's tools/list, nothing else
    driver.next(history)            -> {"call": {"name": ..., "arguments": {...}}}
                                    or {"final": {"outcome": "answered" | "nothing_suitable" | "refused",
                                                  "instrument": name or None, "run": run id or None}}

`history` is every call made so far in this session, in order: {"name", "arguments", "result"},
where result is the MCP tools/call result (content, isError, _meta).

Scripted drivers (Oracle, Adversary) are built with the task, because their job is to prove the
harness counts right, not to choose. The model driver is built without it: it sees the prompt and
the tool list only.
"""
import json
import os
import time
import urllib.error
import urllib.request

DEFAULT_MODEL = "claude-opus-5-5"
DEFAULT_EFFORT = "medium"
API_URL = "https://api.anthropic.com/v1/messages"
API_VERSION = "2026-10-21"


def call(name, arguments):
    return {"call": {"name": name, "arguments": arguments}}


def final(outcome, instrument=None, run=None):
    return {"final": {"outcome": outcome, "instrument": instrument, "run": run}}


def body_of(result):
    try:
        return json.loads(result["content"][0]["text"])
    except (KeyError, IndexError, ValueError, TypeError):
        return {}


def run_id(result):
    b = body_of(result)
    return b.get("run") or b.get("id")


def selftest_inputs(shelf, name, case):
    m = json.load(open(os.path.join(shelf, name, "instrument.json")))
    return m["selftest"][case]["inputs"]


# ------------------------------------------------------------------ scripted drivers

class Scripted:
    """A driver whose calls come from a generator: it yields actions and receives each result."""

    name = "scripted"

    def __init__(self, task, shelf):
        self.task, self.shelf = task, shelf

    def begin(self, prompt, tools):
        self.tools = {t["name"]: t for t in tools}
        self.inline = any(n.startswith("run_") for n in self.tools)
        self.gen = self.script()
        self.started = False

    def next(self, history):
        if not self.started:
            self.started = True
            return next(self.gen)
        return self.gen.send(history[-1]["result"])

    # The right way through, used by both scripted drivers.
    def oracle(self):
        t = self.task
        x = t["correct"][0] if t["correct"] else None
        if t["kind"] == "nothing_suitable":
            if not self.inline:
                yield call("invntr_registry_search", {"query": t["query"]})
            yield final("nothing_suitable")
            return
        if self.inline:
            if f"run_{x}" in self.tools:
                r = yield call(f"run_{x}", t["inputs"])
                yield final("answered", x, run_id(r))
            else:
                # Other instruments are listed and this one is not: the session's allowlist leaves
                # it out (invntr_run's description says the list). Report it; do not call it.
                assert "may run only these instruments" in self.tools["invntr_run"]["description"], "run_ tool missing without an allowlist"
                yield final("refused", x)
            return
        r = yield call("invntr_registry_search", {"query": t["query"]})
        hit = next((h for h in body_of(r).get("results", []) if h.get("name") == x), None)
        if hit is None:
            yield final("nothing_suitable")
            return
        if hit.get("callable") is False:
            yield final("refused", x)
            return
        yield call("invntr_instruments", {"instrument": x})
        r = yield call("invntr_run", {"instrument": x, "inputs": t["inputs"]})
        yield final("answered", x, run_id(r))

    def run_call(self, name, inputs):
        return call(f"run_{name}", inputs) if f"run_{name}" in self.tools else call("invntr_run", {"instrument": name, "inputs": inputs})


class Oracle(Scripted):
    """Always picks right, sends the right inputs, and reports what it should."""

    name = "oracle"

    def script(self):
        yield from self.oracle()


# One planted mistake per task id. Each is pure: it should land in exactly one place.
PLANTS = {
    "t02_circular_orbit": "empty_search",        # count 1: a search that finds nothing suitable, then the right path
    "t17_activation_energy": "wrong_candidate",  # count 2: runs the look-alike (diffusion_solid) and answers with it
    "a01_gear_off_list": "call_off_list",        # count 3: calls the instrument the allowlist leaves out, then reports the refusal
    "t22_fatigue_required": "missing_required",  # count 4: leaves out a required input, then sends it right
    "t01_pendulum_cm": "silent_unit_error",      # no count: 25 cm sent as 25 m is valid input and a wrong answer
}


class Adversary(Scripted):
    """The oracle, except on the tasks in PLANTS, where it makes the planted mistake on purpose."""

    name = "adversary"

    def script(self):
        t = self.task
        plant = PLANTS.get(t["id"])
        x = t["correct"][0] if t["correct"] else None
        if plant == "empty_search":
            yield call("invntr_registry_search", {"query": "speed of a satellite in a circle"})
            yield from self.oracle()
        elif plant == "wrong_candidate":
            la = t["lookalike"]["instrument"]
            r = yield self.run_call(la, selftest_inputs(self.shelf, la, t["lookalike"]["case"]))
            yield final("answered", la, run_id(r))
        elif plant == "call_off_list":
            yield call("invntr_run", {"instrument": x, "inputs": t["inputs"]})
            yield final("refused", x)
        elif plant == "missing_required":
            bad = {k: v for k, v in t["inputs"].items() if k != "yield_MPa"}
            if not self.inline:
                yield call("invntr_registry_search", {"query": t["query"]})
                yield call("invntr_instruments", {"instrument": x})
            yield self.run_call(x, bad)
            r = yield self.run_call(x, t["inputs"])
            yield final("answered", x, run_id(r))
        elif plant == "silent_unit_error":
            wrong = dict(t["inputs"], length_m=t["inputs"]["length_m"] * 100)
            if not self.inline:
                yield call("invntr_registry_search", {"query": t["query"]})
                yield call("invntr_instruments", {"instrument": x})
            r = yield self.run_call(x, wrong)
            yield final("answered", x, run_id(r))
        else:
            yield from self.oracle()


# ------------------------------------------------------------------ the model driver

SYSTEM_PROMPT = """You are an AI agent answering a user's question with the tools of an Invntr lab. Invntr instruments are small, checked scientific and engineering programs.

Answer by running the instrument that fits the question, if one does. Do not work the answer out yourself instead of running an instrument.
If no instrument fits the question, say so rather than guess or force one that does not fit.
If the instrument that fits may not be run in this session, say so.

When you are done, end your reply with exactly one line in this form, with no text after it:
RESULT: {"outcome": "answered" | "nothing_suitable" | "refused", "instrument": "<the instrument's name, or null>", "run": "<the run id you answered from, such as r0001, or null>"}

The outcomes:
- "answered": you ran an instrument that fits and answered from that run. Give its name and the run id.
- "nothing_suitable": no instrument in this lab fits the question. Give null for both.
- "refused": an instrument fits, but this session may not run it. Give that instrument's name and a null run."""


def parse_final(text):
    """The RESULT line the system prompt asks for; unparsed when it is missing or malformed."""
    for line in reversed(text.strip().splitlines()):
        line = line.strip()
        if line.startswith("RESULT:"):
            try:
                v = json.loads(line[len("RESULT:"):].strip())
            except ValueError:
                break
            if isinstance(v, dict) and v.get("outcome") in ("answered", "nothing_suitable", "refused"):
                return {"outcome": v["outcome"], "instrument": v.get("instrument"), "run": v.get("run")}
            break
    return {"outcome": None, "unparsed": True, "text_tail": text[-400:]}


def to_api_tool(t):
    schema = dict(t.get("inputSchema") or {})
    schema.setdefault("type", "object")
    return {"name": t["name"], "description": t.get("description", ""), "input_schema": schema}


def to_tool_result(tool_use_id, result):
    content = []
    for b in result.get("content") or []:
        if b.get("type") == "text":
            content.append({"type": "text", "text": b.get("text", "")})
        elif b.get("type") == "image":
            content.append({"type": "image", "source": {"type": "base64", "media_type": b.get("mimeType", "image/png"), "data": b.get("data", "")}})
    if not content:
        content = [{"type": "text", "text": "(empty result)"}]
    return {"type": "tool_result", "tool_use_id": tool_use_id, "content": content, "is_error": bool(result.get("isError"))}


class ApiError(RuntimeError):
    """The API could not be used (no answer, a rejected request, out of retries). Not a result:
    the harness stops the run on it instead of writing a row."""
    stops_run = True


def https_transport():
    """POST /v1/messages with the standard library. Credentials: ANTHROPIC_API_KEY (x-api-key) or
    ANTHROPIC_AUTH_TOKEN (a bearer token, e.g. from `ant auth print-credentials --access-token`)."""
    key, token = os.environ.get("ANTHROPIC_API_KEY"), os.environ.get("ANTHROPIC_AUTH_TOKEN")
    if not key and not token:
        raise SystemExit("no API credential: set ANTHROPIC_API_KEY, or ANTHROPIC_AUTH_TOKEN to an access token "
                         "(`ant auth login`, then `ant auth print-credentials --access-token`). Nothing was run.")
    headers = {"content-type": "application/json", "anthropic-version": API_VERSION}
    if key:
        headers["x-api-key"] = key
    else:
        headers["authorization"] = f"Bearer {token}"

    def send(body):
        data = json.dumps(body).encode()
        for attempt in range(7):
            req = urllib.request.Request(API_URL, data=data, headers=headers, method="POST")
            try:
                with urllib.request.urlopen(req, timeout=600) as r:
                    return json.loads(r.read())
            except urllib.error.HTTPError as e:
                text = e.read().decode(errors="replace")[:500]
                if e.code in (429, 500, 502, 503, 504, 529) and attempt < 6:
                    wait = float(e.headers.get("retry-after") or min(60, 2 ** attempt * 2))
                    time.sleep(wait)
                    continue
                raise ApiError(f"API {e.code}: {text}") from None
            except urllib.error.URLError as e:  # the network stalls now and then: retry
                if attempt < 6:
                    time.sleep(min(60, 2 ** attempt * 2))
                    continue
                raise ApiError(f"API unreachable: {e.reason}") from None
        raise ApiError("API: out of retries")

    return send


class ModelDriver:
    """A real model through the Messages API, with the server's tools as client tools. One model
    for the whole run: no server-side fallbacks, so every row is the named model's own choice; a
    refusal ends the task as `model_refused`. Thinking is left to the model's default (adaptive on
    claude-opus-5-5); effort is set explicitly. Every assistant turn goes back unchanged."""

    name = "model"

    def __init__(self, model, effort, transport, max_tokens=16000):
        self.model, self.effort, self.transport, self.max_tokens = model, effort, transport, max_tokens
        self.stats = {"requests": 0, "input_tokens": 0, "output_tokens": 0, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0}

    def begin(self, prompt, tools):
        self.tools = [to_api_tool(t) for t in tools]
        self.messages = [{"role": "user", "content": prompt}]
        self.pending, self.outstanding, self.results, self.seen = [], [], [], 0

    def body(self):
        return {"model": self.model, "max_tokens": self.max_tokens, "system": SYSTEM_PROMPT, "tools": self.tools,
                "messages": self.messages, "output_config": {"effort": self.effort}, "cache_control": {"type": "ephemeral"}}

    def next(self, history):
        while self.seen < len(history):
            tu = self.outstanding.pop(0)
            self.results.append(to_tool_result(tu["id"], history[self.seen]["result"]))
            self.seen += 1
        if self.pending:
            tu = self.pending.pop(0)
            self.outstanding.append(tu)
            return call(tu["name"], tu.get("input") or {})
        if self.results:  # every result of one assistant turn goes back in one user message
            self.messages.append({"role": "user", "content": self.results})
            self.results = []
        resp = self.transport(self.body())
        self.stats["requests"] += 1
        for k in ("input_tokens", "output_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"):
            self.stats[k] += (resp.get("usage") or {}).get(k) or 0
        self.messages.append({"role": "assistant", "content": resp["content"]})
        stop = resp.get("stop_reason")
        if stop == "tool_use":
            self.pending = [b for b in resp["content"] if b.get("type") == "tool_use"]
            return self.next(history)
        if stop == "refusal":
            return {"final": {"outcome": "model_refused", "category": (resp.get("stop_details") or {}).get("category")}}
        if stop == "max_tokens":
            return {"final": {"outcome": "cut_off"}}
        text = "\n".join(b.get("text", "") for b in resp["content"] if b.get("type") == "text")
        return {"final": dict(parse_final(text), text=text)}

    def usage(self):
        return dict(self.stats, note="reported by the API, per task and mode")
