# Known answers: readings, and refusals

An instrument is admitted only after it passes its known-answer cases, the `selftest` list in its
`instrument.json`. A case takes one of two forms.

## A case with readings

```json
{"name": "$\\sqrt{4} = 2$", "inputs": {"x": 4}, "expect": {"y": {"value": 2, "rel_tol": 0}}}
```

The instrument must answer, and each reading named in `expect` must match: `{value, rel_tol and/or
abs_tol}`, `{min, max}` or `{equals}`. This is the form every instrument uses today.

## A case that expects a refusal

**On `main`, not in the released 0.2.3.** It needs the first kernel released after 0.2.3 (see below).

```json
{"name": "a negative number has no real root", "inputs": {"x": -1}, "expect_refusal": "x must be zero or positive"}
```

The instrument must **refuse** these inputs, and its own error must contain the text given. Use it
for the limits an instrument states: degenerate geometry (collinear atoms, a zero-length bond),
impossible inputs, a model outside its range. Until now those refusals could only be tested by hand.

The rules, the same in the kernel (`invntr admit`) and in the registry (`crates/registry-core/src/cases.rs`):

- **Only the instrument's own refusal passes.** The instrument writes `{"error": "..."}` to
  `result.json`, and the kernel marks that run `error_source: "instrument"`. A timeout, a missing or
  broken `result.json` (which is what a crash leaves), or inputs the kernel itself rejected never
  pass a refusal case, whatever text their error has. The kernel reads the error the instrument
  wrote, not its exit status: an instrument that writes its error and then exits with a failure
  status has still refused, and passes. A run whose instrument files changed while it ran is marked
  `error_source: "files_changed"` and never passes either, even when the files that ran refused
  with the expected text (on `main`, not in 0.2.3; see [run-records.md](run-records.md)).
- **The error must contain the text** (an exact, case-sensitive substring). Another reason fails the
  case. So does an answer: an instrument that returns readings for inputs it should refuse fails.
- **The text must be at least 8 characters**: enough to name the reason, not one letter any error has.
- **A case has `expect` or `expect_refusal`, not both.** Make two cases.
- **At least one case must have readings.** Refusal cases show only where an instrument says no. A
  program that refuses everything would pass any number of them, so an instrument whose cases all
  expect refusals is never admitted.

Write the expected text the way you write a known answer: from the instrument's stated limits,
before you run it.

### Where refusal cases go

| Reader | What it does with a refusal case |
|---|---|
| `invntr admit`, `invntr_selftest` | runs it and grades it as above; the report shows `expect_refusal`, the error it got, and why it passed or failed |
| `invntr publish` | the receipt grades it again from the journalled run, as the kernel did |
| `invntr challenge` and the registry's secret challenge inputs | never start from a refusal case: they nudge inputs by up to 8 %, and a nudge off a limit asks a different question. Draws for an instrument without refusal cases are unchanged |
| Registry package rules (`invntr registry submit`) | accepted under the rules above |
| Registry diff (`loosens-checks`) | changing a case's expected refusal, or turning it into a case with readings, is flagged as loosening; renaming it is not |
| Registry record (`selftests` in search results) | a refusal case carries `"refuses": "<the text>"` beside its name |
| Volunteer checks (`invntr registry verify`) and votes | each case is reported with its verdict (below) |
| `invntr agree` | compares the two labs' selftest runs as before: both refused is agreement. It does not compare the refusal's wording |

### What a volunteer check reports (changed on `main`)

A volunteer's check sends one outcome per case, and the registry counts a check only when every
outcome's `status` is `"ok"`. Until now `status` was the run's status, so a case that ran but missed
its expected readings was still sent as `"ok"`. Now `status` is the case's **verdict**:

- `"ok"`: the case gave its known answer (for a refusal case: the instrument refused, with the
  reason). A refusal case's `values` are then `{"refusal": "<the text the case expects>"}`: the
  manifest's text, not the instrument's whole error. The registry compares text exactly, and an
  error can carry a number or a path that differs between two honest machines.
- `"wrong_answer"`: the run finished, with readings outside the expected ones.
- `"not_refused"`: a refusal case was answered instead.
- otherwise the run's own status (`"failed"`, `"refused"`, `"invalid"`, `"not run"`).

The run's own status is sent as well, as `run_status`. Checks from older kernels carry run statuses.
This is covered by a unit test of the client (`registry::tests::a_check_reports_each_cases_verdict`)
and by whole verification jobs, from claim to quorum, against the stand-in registry in
`tests/registry_client.rs`: a refusal case that passes, one answered instead (`not_refused`), and a
wrong reading (`wrong_answer`). The quorum's state is checked on macOS only. Against the real
Worker it has **not been run**.

## Kernels that do not know `expect_refusal`

The manifest format has **no field that says "needs kernel X or later"**. Unknown top-level keys are
ignored, and a case is checked only for `expect`. So an older kernel cannot be told ahead; it fails
at the case. Measured with the released 0.2.3 on an instrument with one case of each form:

```text
$ invntr admit sqrtr          # 0.2.3
[1/1] admitting sqrtr... FAIL (0.0s): sqrtr: selftest case "a negative number has no real root" has no "expect"; a case that only checks the program exits is not a test
$ invntr registry submit instruments/sqrtr --dry-run      # 0.2.3
invntr: selftest case 2 has no expect (a case that only checks the program exits proves nothing: give expected readings with tolerances)
```

`invntr registry install` on 0.2.3 checks a downloaded package with the same rules, so it refuses
such a package with the same "selftest case N has no expect". (Read in 0.2.3's source, where
install and volunteer checks both call the package rules; **not run**, because no such package is
on the registry.) A 0.2.3 volunteer cannot check such a
version either: the same package check fails before anything runs, so it reports nothing. (How soon
the registry hands that claimed job to another volunteer is the registry's claim rule; not tested
here.) Nothing is admitted or verified wrongly; the message is just misleading, because
the case does have an expectation.

What this kernel does so the next new form fails clearly: a case key that starts with `expect` and
that the kernel does not know (say a future `expect_warning`) is refused with "uses
\"expect_warning\", a kind of known answer this version of Invntr does not know", and the hint says
a newer Invntr may know it. Not done: a manifest field such as `"needs_invntr": "0.2.4"` that a
kernel compares with its own version before reading the cases. That needs the release's version
number, which is decided when it is released.

Until a release has this, an instrument with a refusal case cannot be installed by 0.2.3 users. Do
not add refusal cases to instruments on the registry before that release is out.
