#!/usr/bin/env python3
"""Repeat the Alder Bend abstention battery with Qwen through OpenRouter."""

import argparse
import concurrent.futures
import getpass
import json
import os
from pathlib import Path

import abstention_battery as battery


MODEL = "qwen/qwen3.8-27b"
ENDPOINT = "https://openrouter.ai/api/v1/chat/completions"
MODES = ("off", "low", "medium", "xhigh")


def request_body(case, mode, provider):
    baseline = battery.request_body(case, "off")
    return {
        "model": MODEL,
        "messages": baseline["messages"],
        "response_format": baseline["response_format"],
        "temperature": 0 if mode == "off" else 1,
        "max_tokens": baseline["max_tokens"],
        "stream": True,
        "reasoning": {"effort": "none" if mode == "off" else mode},
        "provider": {"only": [provider], "allow_fallbacks": False, "require_parameters": True},
    }


def probe(call, case):
    with concurrent.futures.ThreadPoolExecutor(max_workers=len(MODES)) as executor:
        results = list(executor.map(lambda mode: call(case, mode, 0), MODES))
    ready = True
    for row in results:
        usage = row.get("usage", {})
        thinking = (usage.get("completion_tokens_details") or {}).get("reasoning_tokens")
        try:
            response = json.loads(row["content"])
        except ValueError:
            response = {}
        valid = (
            row.get("finish_reason") == "stop" and not row.get("error")
            and isinstance(response, dict) and set(response) == {"status", "claims"}
            and row.get("provider") and usage
            and (thinking in (None, 0) if row["mode"] == "off" else bool(thinking))
        )
        print(json.dumps({
            "mode": row["mode"], "model": row.get("model"), "provider": row.get("provider"),
            "seconds": row["seconds"], "finish": row.get("finish_reason"),
            "error": row.get("error"), "output": usage.get("completion_tokens"),
            "reasoning": thinking, "cost": usage.get("cost"), "valid": bool(valid),
        }), flush=True)
        ready &= bool(valid)
    return ready


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--provider", required=True, help="OpenRouter endpoint tag")
    parser.add_argument("--parallel", default=7, type=int, choices=range(1, 8))
    parser.add_argument("--probe", action="store_true", help="Check each mode before running the battery")
    args = parser.parse_args()
    if not args.probe and args.output is None:
        parser.error("specify --output or --probe")
    cases = battery.catalog()
    key = os.environ.get("OPENROUTER_API_KEY") or getpass.getpass("OpenRouter API key: ")
    if not key:
        parser.error("set OPENROUTER_API_KEY or enter a key")

    def call(case, mode, repetition):
        return battery.stream_completion(
            case, mode, repetition, key, request_body(case, mode, args.provider), ENDPOINT,
        )

    if args.probe and not probe(call, next(case for case in cases if case["id"] == "ruth_email")):
        parser.exit(1, "One or more probe calls failed.\n")
    if args.output is not None:
        battery.run(cases, MODES, battery.REPETITIONS, args.parallel, call, args.output)


if __name__ == "__main__":
    main()
