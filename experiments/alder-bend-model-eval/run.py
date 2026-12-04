#!/usr/bin/env python3
"""Run the Alder Bend excerpts through the authenticated Niccolò HTTP API."""

import argparse
import json
import sys
import time
import urllib.error
import urllib.request
import uuid
from pathlib import Path


FIXTURE = Path(__file__).with_name("fixtures.json")


class ApiError(Exception):
    def __init__(self, method, path, status, detail):
        super().__init__(f"{method} {path}: {status} {detail}")
        self.status = status


class Api:
    def __init__(self, url, token, workspace, *, timeout=360):
        self.base_url = url.rstrip("/")
        self.token = token
        self.workspace = workspace
        self.timeout = timeout

    def request(self, path, body=None, *, expected=200):
        method = "GET" if body is None else "POST"
        data = None if body is None else json.dumps(body).encode()
        request = urllib.request.Request(
            self.base_url + path, data=data,
            headers={"Content-Type": "application/json"},
        )
        request.add_unredirected_header("Authorization", f"Bearer {self.token}")
        try:
            with urllib.request.urlopen(request, timeout=self.timeout) as response:
                if response.status != expected:
                    raise ApiError(method, path, response.status, f"expected {expected}")
                return json.load(response)
        except urllib.error.HTTPError as error:
            raise ApiError(method, path, error.code, error.read(2048).decode(errors="replace")) from error
        except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as error:
            raise ApiError(method, path, "transport", str(error)) from error

    def new_situation(self, focus):
        path = f"/v1/workspaces/{self.workspace}/situations/{uuid.uuid4()}"
        self.request(path, {"focus": focus}, expected=201)
        return path


def add_source(api, base, source):
    artifact = f"{base}/artifacts/{uuid.uuid4()}"
    api.request(artifact, {"artifact_type": source["type"], "label": source["label"]}, expected=201)
    path = f"{artifact}/representations/{uuid.uuid4()}"
    api.request(path, {
        "representation_type": "HUMAN_TRANSCRIPTION",
        "producer_type": "USER",
        "producer_label": "Investigator",
        "scope_locator": source["scope"],
        "content": source["content"],
        "completeness_status": "PARTIAL",
        "epistemic_qualification": f"Supplied excerpt attributed to {source['attributed_to']}.",
        "source_attribution": source["source_attribution"],
    }, expected=201)
    return path


def note_for(sources):
    return "\n\n".join(
        f"{source['label']}\nAttributed to {source['attributed_to']}.\n"
        f"{source['scope']}\n{source['content']}"
        for source in sources
    )


def review_excerpts(draft, sources):
    checks = []
    for number, item in enumerate(draft["objects"], start=1):
        excerpt = item["source_excerpt"]
        # A verbatim match locates text. Whether it supports the claim is a rubric judgment.
        matching = [
            source["id"] for source in sources
            if excerpt in source["content"] or source["content"] in excerpt
        ]
        checks.append({"object": number, "exact_content_match_sources": matching})
    return checks


def capture(action):
    started = time.monotonic()
    try:
        result = {"response": action()}
    except ApiError as error:
        result = {"error": str(error), "http_status": error.status}
    return {**result, "elapsed_ms": round((time.monotonic() - started) * 1000)}


def analyze(api, base, goal, prior):
    analysis_id, operation_id = str(uuid.uuid4()), str(uuid.uuid4())
    operation = f"{base}/bff/operations/{operation_id}"
    analysis = f"{base}/analysis-snapshots/{analysis_id}"
    invocation = capture(lambda: api.request(
        f"{base}/bff/intents/{operation_id}/sync",
        {
            "analysis_id": analysis_id, "intent": "UNDERSTAND", "goal": goal,
            "reanalysis_of": prior, "step_budget": 32, "context": {},
        },
    ))
    # Synthesis can be published before a later step fails.
    output = capture(lambda: api.request(f"{analysis}/output"))
    return {
        "analysis_id": analysis_id,
        "operation_id": operation_id,
        "reanalysis_of": prior,
        "operation": invocation,
        "steps": capture(lambda: api.request(f"{operation}/agentic")),
        "budget": capture(lambda: api.request(f"{operation}/budget")),
        "reasoning_input": capture(lambda: api.request(f"{analysis}/bff/reasoning-input")),
        "output": output,
        "claims": capture(lambda: api.request(f"{analysis}/bff/epistemic")) if "response" in output else None,
    }


def synthesis_published(analysis):
    return "response" in analysis["output"] and "response" in (analysis["claims"] or {})


def analysis_ready_for_review(analysis):
    operation = analysis["operation"].get("response", {}).get("operation", {})
    return (
        operation.get("state") in {"SUCCEEDED", "WAITING_FOR_HUMAN"}
        and synthesis_published(analysis)
    )


def run_case(api, case, runs, save):
    base = api.new_situation(case["focus"])
    run = {"case": case["id"], "situation_id": base.rsplit("/", 1)[-1], "cuts": []}
    runs.append(run)
    sources, representations = [], {}
    prior = None
    for cut in case["cuts"]:
        print(f"Running {case['id']}/{cut['id']}", file=sys.stderr, flush=True)
        for source in cut["sources"]:
            representations[source["id"]] = add_source(api, base, source)
            sources.append(source)
        draft = capture(lambda: api.request(
            f"{base}/epistemic/workbench/input-draft", {"text": note_for(sources)},
        ))
        if "response" in draft:
            draft["excerpt_checks"] = review_excerpts(draft["response"]["draft"], sources)
        analysis = analyze(api, base, case["goal"], prior)
        if "response" in analysis["reasoning_input"]:
            prior = analysis["analysis_id"]
        run["cuts"].append({
            "cut": cut["id"],
            "available_sources": list(representations),
            "draft": draft,
            "analysis": analysis,
            "synthesis_published": synthesis_published(analysis),
            "analysis_ready_for_review": analysis_ready_for_review(analysis),
            "semantic_review": [
                {**criterion, "draft": None, "analysis": None, "notes": None}
                for criterion in cut["rubric"]
            ],
        })
        save()
    histories = {}
    for source_id, path in representations.items():
        histories[source_id] = capture(lambda: api.request(f"{path}/analysis-history"))
    run["source_histories"] = histories
    for cut in run["cuts"]:
        analysis = cut["analysis"]
        frozen = analysis["reasoning_input"].get("response", {})
        actual = [
            source_id for source_id, history in histories.items()
            if any(row["analysis_id"] == analysis["analysis_id"]
                   for row in history.get("response", {}).get("records", []))
        ]
        cut["source_isolation_verified"] = (
            set(actual) == set(cut["available_sources"])
            and frozen.get("artifact_representation_count_included") == len(actual)
            and frozen.get("artifact_packet_truncated") is False
            and (frozen.get("workbench_support") or {}).get("routes", []) == []
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--api", default="http://127.0.0.1:38080")
    parser.add_argument("--workspace", type=uuid.UUID, required=True)
    parser.add_argument("--token-file", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True, help="new JSON report path")
    fixture = json.loads(FIXTURE.read_text(encoding="utf-8"))
    parser.add_argument("--case", choices=[case["id"] for case in fixture["cases"]])
    args = parser.parse_args()
    token = args.token_file.read_text(encoding="utf-8").strip()
    if not token:
        parser.error("token file is empty")
    api = Api(args.api, token, args.workspace)
    cases = [case for case in fixture["cases"] if not args.case or case["id"] == args.case]
    report = {"format_version": 1, "status": "running", "cases": []}
    # Reserve a new report path. Incremental checkpoints retain completed runs if an API call fails.
    args.output.touch(exist_ok=False)

    def save():
        args.output.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

    save()
    try:
        for case in cases:
            run_case(api, case, report["cases"], save)
            save()
    except ApiError as error:
        report["setup_error"] = str(error)
    completed = (
        [len(run["cuts"]) for run in report["cases"]] == [len(case["cuts"]) for case in cases]
        and all(
            cut.get("source_isolation_verified") is True
            and "response" in cut["draft"]
            and cut["analysis_ready_for_review"]
            for case in report["cases"] for cut in case["cuts"]
        )
    )
    report["status"] = "captured" if completed else "incomplete"
    save()
    return 0 if completed else 1


if __name__ == "__main__":
    sys.exit(main())
