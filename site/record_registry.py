"""Record what the public registry serves, so the site can say it without a network call at build time.

    python3 site/record_registry.py [--registry https://instruments.invntr.dev] [--date YYYY-MM-DD]

Reads (GET only) the registry's /v1/stats and, for every instrument folder in this repository,
/v1/instruments/<name>/latest. Writes site/data/registry_listing.json: per instrument the version the
registry lists (or null when it lists none) and its number of known answers, the registry's own counts,
and the date of the recording. The build reads that file; a newer listing is a new recording.
"""
import argparse
import datetime
import json
import time
import urllib.error
import urllib.request
from pathlib import Path

SITE = Path(__file__).resolve().parent
REPO = SITE.parent
OUT = SITE / "data" / "registry_listing.json"


def get(url, tries=3):
    """(status, JSON or None). A 404 is an answer (not listed); other failures are retried, then raised."""
    for k in range(tries):
        try:
            req = urllib.request.Request(url, headers={"User-Agent": "invntr-site-recorder", "Accept": "application/json"})
            with urllib.request.urlopen(req, timeout=40) as r:
                return r.status, json.loads(r.read())
        except urllib.error.HTTPError as e:
            if e.code == 404:
                return 404, None
            err = e
        except (urllib.error.URLError, TimeoutError) as e:
            err = e
        time.sleep(3 * (k + 1))
    raise SystemExit(f"could not read {url}: {err}")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--registry", default="https://instruments.invntr.dev")
    ap.add_argument("--date", default=datetime.date.today().isoformat())
    a = ap.parse_args()
    base = a.registry.rstrip("/")
    _, stats = get(f"{base}/v1/stats")
    names = sorted(p.parent.name for p in (REPO / "instruments").glob("*/instrument.json"))
    listing = {}
    for n in names:
        status, rec = get(f"{base}/v1/instruments/{n}/latest")
        repo_version = json.loads((REPO / "instruments" / n / "instrument.json").read_text())["version"]
        listing[n] = {"listed_version": rec.get("version") if rec else None,
                      "listed_known_answers": len(rec.get("selftests") or []) if rec else None,
                      "repository_version": repo_version}
        print(f"{n:28s} repository {repo_version:8s} registry {listing[n]['listed_version'] or 'not listed'}")
    data = {"format": "invntr-registry-listing-1", "registry": base, "recorded": a.date,
            "how": "GET /v1/stats and GET /v1/instruments/<name>/latest for every instrument folder in the repository (site/record_registry.py)",
            "stats": {k: stats.get(k) for k in ("instruments", "verified", "outside_checks", "households", "quorum", "min_account_days")},
            "instruments": listing}
    OUT.write_text(json.dumps(data, indent=1, sort_keys=True) + "\n")
    print(f"wrote {OUT.relative_to(REPO)}")


if __name__ == "__main__":
    main()
