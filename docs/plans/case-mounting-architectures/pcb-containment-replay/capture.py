"""Recover the ordered board geometry at the accepted stale Case submission."""
import argparse
import importlib
import json
import os
from pathlib import Path
import subprocess
import sys


def replace_once(source, old, new):
    if source.count(old) != 1:
        raise RuntimeError(f"expected a single capture hook: {old}")
    return source.replace(old, new)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("harness", type=Path, help="extracted component_audit.py")
    parser.add_argument("output", type=Path)
    parser.add_argument("--demo", default="Split 42", choices=["Split 42", "Macro 12"])
    parser.add_argument("--reference", type=Path, required=True, help="original capture JSON")
    config = parser.parse_args()

    sys.path.insert(0, str(config.harness.resolve().parent))
    audit = importlib.import_module(config.harness.stem)
    anchor = "if (caseReturn && patchFinal && res===true) lastPacket.set(id,p);"
    audit.probe = replace_once(audit.probe, anchor, anchor + """
            if (caseReturn && res===true && state().mode==='stale'
                && p.board?.surfaces?.length && !window.containmentCapture) {
                const {thickness, contours, holes, surfaces}=p.board;
                const geometry={thickness, contours, holes, surfaces};
                const names=['contours', 'holes', 'surfaces'];
                const fingerprints=Object.fromEntries(names.map(k=>[k,[geometry[k].length,hash(stableJson(geometry[k]))]]));
                window.containmentCapture={geometry,fingerprints};
            }
    """)
    run_previous = audit.run

    def capture(browser, pipe, args, record, save):
        run_previous(browser, pipe, args, record, save)
        profile = Path(browser.directory.name) / "profile"
        port = (profile / "DevToolsActivePort").read_text().splitlines()[0]
        session = f"pcb-containment-{os.getpid()}"
        agent = ["agent-browser", "--session", session, "--cdp", port, "--json"]
        expression = r"""
          JSON.stringify(window.containmentCapture, (_, value) => {
            if (typeof value === 'number' && !Number.isFinite(value)) throw new Error('Nonfinite capture');
            if (value === '__replay_negative_zero__') throw new Error('Capture marker in source');
            return Object.is(value, -0) ? '__replay_negative_zero__' : value;
          })
        """
        try:
            raw = subprocess.check_output(agent + ["--max-output", "8000000", "eval", expression])
        finally:
            subprocess.run(agent + ["close"], stdout=subprocess.DEVNULL, check=True)
        reply = json.loads(raw)
        if not reply["success"]:
            raise RuntimeError(reply)
        encoded = reply["data"]["result"]
        marker = '"__replay_negative_zero__"'
        capture = json.loads(encoded.replace(marker, "-0.0"))
        reference = json.loads(config.reference.read_text())
        assert reference["newPose"] == record["newPose"]
        assert reference["oldPose"] == record["oldPose"]
        assert reference["assets"] == record["assets"]
        expected = next(
            entry["packet"]["board"]
            for entry in reference["callLog"]
            if entry.get("case") and entry["fn"] == "setScene" and entry["mode"] == "stale"
            and entry.get("accepted") is True and entry["packet"]["board"]["surfaces"][0] > 0
        )
        assert capture["geometry"]["thickness"] == expected["thickness"]
        assert capture["fingerprints"] == {k: expected[k] for k in capture["fingerprints"]}
        print("capture", json.dumps({
            "demo": config.demo, "before": record["oldPose"], "after": record["newPose"],
            "fingerprints": capture["fingerprints"], "signedZeros": encoded.count(marker),
        }), flush=True)
        config.output.write_text(json.dumps(capture["geometry"], separators=(",", ":")) + "\n")

    audit.run = capture
    sys.argv = [str(config.harness), config.output.stem + "-capture", "--demo", config.demo]
    audit.main()


if __name__ == "__main__":
    main()
