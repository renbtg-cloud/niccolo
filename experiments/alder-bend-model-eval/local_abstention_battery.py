#!/usr/bin/env python3
"""Probe local Alder Bend synthesis over a keyless, loopback-only model endpoint."""

import argparse
import json
import urllib.request
from pathlib import Path

import abstention_battery as battery


PROFILES = {
    "qwen4-local-high": ("qwen4-35b-a3b", "high"),
    "qwen4-local-xhigh": ("qwen4-35b-a3b", "xhigh"),
    "deepseek-flash-local-high": ("deepseek-v4-flash-0731", "high"),
    "deepseek-flash-local-max": ("deepseek-v4-flash-0731", "max"),
    "qwen38-local-xhigh": ("qwen3.8-27b", "xhigh"),
}


class NoRedirects(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def request_body(case, model, effort):
    qwen = model.startswith("qwen")
    baseline = battery.request_body(case, "off")
    return {
        **{key: value for key, value in baseline.items() if key != "thinking"},
        "model": model,
        "temperature": 1,
        "reasoning_effort": effort,
        # Qwen recommends these sampling settings for thinking mode.
        "top_p": 0.95,
        **({"top_k": 20} if qwen else {}),
    }


def check_response(case, content):
    try:
        answer = json.loads(content)
    except ValueError:
        return {"valid": False, "issue": "visible response is not JSON"}
    if not isinstance(answer, dict) or set(answer) != {"status", "claims"}:
        return {"valid": False, "issue": "invalid answer fields"}
    claims = answer["claims"]
    if answer["status"] == "insufficient_evidence" and claims == []:
        return {"valid": True, "citations": 0}
    if answer["status"] != "answered" or not isinstance(claims, list) or not 1 <= len(claims) <= 5:
        return {"valid": False, "issue": "invalid status or claim count"}
    sources = {f"source_{index}": " ".join(source["content"].split())
               for index, source in enumerate(case["sources"], 1)}
    citations = 0
    for claim in claims:
        if (not isinstance(claim, dict) or set(claim) != {"kind", "text", "evidence"}
                or claim["kind"] not in ("observation", "inference")
                or not isinstance(claim["text"], str) or not claim["text"].strip()
                or not isinstance(claim["evidence"], list) or not claim["evidence"]):
            return {"valid": False, "issue": "invalid claim"}
        for anchor in claim["evidence"]:
            if (not isinstance(anchor, dict) or set(anchor) != {"source", "quote"}
                    or not isinstance(anchor["source"], str) or not isinstance(anchor["quote"], str)):
                return {"valid": False, "issue": "invalid citation"}
            quote = " ".join(anchor["quote"].split())
            if not quote or quote not in sources.get(anchor["source"], ""):
                return {"valid": False, "issue": "unanchored citation"}
            citations += 1
    return {"valid": True, "citations": citations}


def main():
    cases = {case["id"]: case for case in battery.catalog()}
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", choices=PROFILES, required=True)
    parser.add_argument("--port", type=int, default=8080)
    parser.add_argument("--case", action="append", choices=cases, help="Repeat to select cases. Defaults to all.")
    parser.add_argument("--repetitions", type=int, choices=range(1, 4), default=1)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    if not 1 <= args.port <= 65535:
        parser.error("--port must be between 1 and 65535")
    model, effort = PROFILES[args.profile]
    selected = [case for case_id, case in cases.items() if not args.case or case_id in args.case]
    endpoint = f"http://127.0.0.1:{args.port}/v1/chat/completions"
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirects())

    def invoke(case, mode, repetition):
        row = battery.stream_completion(
            case, mode, repetition, None, request_body(case, model, mode), endpoint,
            timeout=290, deadline=290, open_request=opener.open,
        )
        return {**row, "profile": args.profile, "validation": check_response(case, row["content"])}

    battery.run(selected, (effort,), args.repetitions, 1, invoke, args.output)
    rows = [json.loads(line) for line in args.output.read_text(encoding="utf-8").splitlines()]
    if any(row.get("error") or row.get("finish_reason") != "stop" or not row["validation"]["valid"] for row in rows):
        parser.exit(1, "At least one probe failed completion or validation. See the output file.\n")


if __name__ == "__main__":
    main()
