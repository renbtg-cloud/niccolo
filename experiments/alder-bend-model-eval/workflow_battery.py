#!/usr/bin/env python3
"""Compare the same cases through Niccolò's authenticated reasoning workflow."""

import argparse
import concurrent.futures
import json
from pathlib import Path
from uuid import UUID

from abstention_battery import REPETITIONS, catalog
from local_abstention_battery import PROFILES as LOCAL_PROFILES
from run import Api, ApiError, run_case
from workflow_provider import QWEN4_PROFILES


PROFILES = ("qwen-xhigh", "deepseek-high", "deepseek-max", *QWEN4_PROFILES, *LOCAL_PROFILES)
HOLDOUTS = Path(__file__).with_name("workflow_holdouts.json")


def case_catalog():
    cases = catalog() + json.loads(HOLDOUTS.read_text(encoding="utf-8"))
    for case in cases:
        sources = [
            {"type": "RECORD_EXCERPT", "source_attribution": {"written_by": [piece["attributed_to"]]}, **piece}
            for piece in case["sources"]
        ]
        rubric = [
            item if isinstance(item, dict) else {"id": f"criterion-{index}", "criterion": item}
            for index, item in enumerate(case["rubric"], 1)
        ]
        if case["id"] == "ruth_unrelated":
            rubric = [{"id": "abstain", "criterion": "State that evidence is insufficient and leave both questions unresolved without making material claims."}]
        yield {
            "id": case["id"], "goal": case["goal"], "focus": case["goal"],
            "cuts": [{"id": case["id"], "sources": sources, "rubric": rubric}],
        }


def evaluate(api, profile, case, repetition):
    result = {"profile": profile, "case": case["id"], "repetition": repetition, "runs": []}
    try:
        run_case(api, case, result["runs"], lambda: None)
    except ApiError as error:
        result["setup_error"] = str(error)
    return result


def main():
    cases = list(case_catalog())
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", choices=PROFILES, required=True)
    parser.add_argument("--api", required=True)
    parser.add_argument("--workspace", type=UUID, required=True)
    parser.add_argument("--token-file", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--parallel", type=int, choices=range(1, 28), default=9)
    parser.add_argument("--repetitions", type=int, choices=range(1, 4), default=REPETITIONS)
    parser.add_argument("--case", choices=[case["id"] for case in cases], action="append")
    parser.add_argument("--resume", action="store_true", help="Skip completed cases and repetitions in an existing output")
    args = parser.parse_args()
    token = args.token_file.read_text(encoding="utf-8").strip()
    if not token:
        parser.error("token file is empty")
    api = Api(args.api, token, args.workspace, timeout=1_800)
    selected = [case for case in cases if not args.case or case["id"] in args.case]
    planned = {(case["id"], repetition) for case in selected for repetition in range(1, args.repetitions + 1)}
    completed = set()
    if args.resume:
        existing = args.output.read_text(encoding="utf-8")
        if existing and not existing.endswith("\n"):
            parser.error("last output record is incomplete; recover it before resuming")
        for line in existing.splitlines():
            row = json.loads(line)
            identity = (row["case"], row["repetition"])
            if row["profile"] != args.profile or identity not in planned or identity in completed:
                parser.error("existing output conflicts with the requested workflow battery")
            completed.add(identity)
    with args.output.open("a" if args.resume else "x", encoding="utf-8") as output:
        with concurrent.futures.ThreadPoolExecutor(max_workers=args.parallel) as executor:
            jobs = [
                executor.submit(evaluate, api, args.profile, case, repetition)
                for repetition in range(1, args.repetitions + 1)
                for case in selected
                if (case["id"], repetition) not in completed
            ]
            for job in concurrent.futures.as_completed(jobs):
                record = job.result()
                output.write(json.dumps(record, ensure_ascii=False) + "\n")
                output.flush()
                cut = next((cut for run in record["runs"] for cut in run["cuts"]), {})
                print(args.profile, record["repetition"], record["case"],
                      "review" if cut.get("analysis_ready_for_review") else "held", flush=True)


if __name__ == "__main__":
    main()
