import json
import re
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
WORKFLOW = ROOT / ".forgejo/workflows/deep-verification.yml"
CATALOG = ROOT / "scripts/ci-suites.json"
TAG = "startsWith(github.ref, 'refs/tags/v')"
RELEASE = (
    f"(github.event_name == 'push' && {TAG}) "
    "|| (github.event_name == 'workflow_dispatch' && inputs.profile == 'release')"
)
SEED_RUNS = (
    "(github.event_name == 'push' || github.event_name == 'workflow_dispatch' "
    "|| github.event_name == 'schedule') "
    "&& (github.ref == 'refs/heads/main' || github.ref == 'main') "
    "&& !(github.event_name == 'workflow_dispatch' && inputs.profile == 'release')"
)
SAVE_RUNS = f"SKWD_CACHE_SAVE: ${{{{ {SEED_RUNS} }}}}"
PROFILE_INPUT = """  workflow_dispatch:
    inputs:
      profile:
        description: Cargo profile to build and test; release runs the shipping-profile suites
        required: false
        default: ci
        type: choice
        options: [ci, release]
"""


def workflow_step(workflow, needle):
    return next(step for step in workflow.split("      - name:") if needle in step)


def step_input(step, name):
    return re.search(rf"(?m)^\s+{name}: (.+)$", step).group(1)


CACHE_WRITERS = {
    ("push", "refs/heads/main", "ci"): True,
    ("schedule", "refs/heads/main", "ci"): True,
    ("schedule", "main", "ci"): True,
    ("workflow_dispatch", "refs/heads/main", "ci"): True,
    ("workflow_dispatch", "refs/heads/main", "release"): False,
    ("workflow_dispatch", "refs/heads/feature", "ci"): False,
    ("push", "refs/heads/feature", "ci"): False,
    ("push", "refs/tags/v1.0.0", "ci"): False,
    ("pull_request", "refs/pull/1/head", "ci"): False,
}


def saves_cache(expression, event, ref, profile):
    code = expression.replace("&&", " and ").replace("||", " or ")
    code = re.sub(r"!(?!=)", " not ", code).replace("startsWith(", "starts_with(")
    code = code.replace("github.event_name", repr(event)).replace("github.ref", repr(ref))
    code = code.replace("inputs.profile", repr(profile))
    return eval(code, {"starts_with": str.startswith})


class RequiredGateTests(unittest.TestCase):
    def test_only_trunk_writes_cache(self):
        workflow = WORKFLOW.read_text(encoding="utf-8")
        expression = re.search(r"SKWD_CACHE_SAVE: \$\{\{ (.+) \}\}", workflow).group(1)
        wrong = [case for case, saves in CACHE_WRITERS.items() if saves_cache(expression, *case) is not saves]
        self.assertEqual(wrong, [])

    def test_workflow_emits_the_exact_catalog_and_retains_reports(self):
        workflow = WORKFLOW.read_text(encoding="utf-8")
        value = json.loads(CATALOG.read_text(encoding="utf-8"))
        suites = [suite["id"] for suite in value["suites"]]
        self.assertEqual(len(suites), len(set(suites)))
        for suite in suites:
            self.assertEqual(workflow.count(f"--suite {suite}"), 1, suite)
        self.assertIn("name: Forgejo / Paper required", workflow)
        self.assertIn("pull_request: {}", workflow)
        self.assertIn("SKWD_VERIFY_ROOT: .ci/checkouts/skwd-verify", workflow)
        self.assertIn(
            'if: always()\n        run: python3 "$SKWD_VERIFY_ROOT/scripts/ci-report.py" aggregate',
            workflow,
        )
        self.assertIn("retention-days: 14", workflow)
        self.assertIn(
            "actions/upload-artifact@c6a3b2bd78b3985e4b2f15397fec357f0fd808de",
            workflow,
        )

    def test_blocked_suites_skip_pipe(self):
        workflow = WORKFLOW.read_text(encoding="utf-8")
        step = workflow_step(workflow, "Record blocked suites")
        self.assertNotRegex(step, r"\|\s*grep -q")
        self.assertIn('grep -qxF -- "$suite" <<<"$present"', step)

    def test_cache_saves_outside_prs(self):
        workflow = WORKFLOW.read_text(encoding="utf-8")
        self.assertIn(SAVE_RUNS, workflow)
        self.assertNotRegex(workflow, r"actions/cache@")
        restore = workflow_step(workflow, "Restore compiled cache")
        self.assertRegex(
            step_input(restore, "restore-keys"), r"^\$\{\{ env\.SKWD_CACHE_SAVE != 'true' && "
        )
        check = workflow_step(workflow, "Check compiled output")
        self.assertIn("env.SKWD_CACHE_SAVE == 'true'", check)
        self.assertIn("steps.compiled-cache.outputs.cache-hit != 'true'", check)
        save = workflow_step(workflow, "Save compiled cache")
        self.assertIn("steps.compiled.outputs.present == 'true'", save)
        self.assertEqual(step_input(save, "key"), "${{ steps.compiled-cache.outputs.cache-primary-key }}")
        self.assertEqual(step_input(save, "path"), step_input(restore, "path"))

    def test_cold_cache_runs_gate(self):
        workflow = WORKFLOW.read_text(encoding="utf-8")
        restore = workflow_step(workflow, "Restore compiled cache")
        lookup = workflow_step(workflow, "Look up the compiled cache")
        self.assertEqual(step_input(lookup, "key"), step_input(restore, "key"))
        self.assertEqual(step_input(lookup, "path"), step_input(restore, "path"))
        self.assertIn("lookup-only: true", lookup)
        self.assertIn("warm: ${{ steps.compiled.outputs.cache-hit == 'true' }}", workflow)
        gate = workflow.split("\n  deep:\n")[1]
        self.assertIn("needs: [cache]", gate)
        condition = re.search(r"(?m)^    if: (.+)$", gate).group(1)
        self.assertTrue(condition.startswith("${{ !cancelled() && "), condition)
        self.assertIn("needs.cache.outputs.warm != 'true'", condition)

    def test_tags_run_release_profile(self):
        workflow = WORKFLOW.read_text(encoding="utf-8")
        self.assertIn("push:\n    branches: [main]\n    tags: ['v*']\n", workflow)
        self.assertIn(f"SKWD_CARGO_PROFILE: ${{{{ ({RELEASE}) && 'release' || 'ci' }}}}", workflow)
        self.assertNotRegex(workflow, r"--release\b|target/release")
        commands = re.findall(r"cargo (?:build|test) [^\n]+", workflow)
        self.assertTrue(commands)
        for command in commands:
            self.assertIn('--profile "$SKWD_CARGO_PROFILE"', command)
        for key in re.findall(r"key: (paper-.+)", workflow):
            self.assertIn("${{ env.SKWD_CARGO_PROFILE }}", key)
        restore = workflow_step(workflow, "Restore compiled cache")
        self.assertIn("env.SKWD_CARGO_PROFILE", step_input(restore, "restore-keys"))
        self.assertIn('if [ -d "target/$SKWD_CARGO_PROFILE" ]; then', workflow_step(workflow, "Check compiled output"))
        self.assertIn(f"    if: {SEED_RUNS}\n", workflow.split("\n  deep:\n")[0])
        gate = re.search(r"(?m)^    if: (.+)$", workflow.split("\n  deep:\n")[1]).group(1)
        self.assertTrue(gate.startswith(f"${{{{ !cancelled() && ({TAG} || "), gate)

    def test_dispatch_picks_profile(self):
        workflow = WORKFLOW.read_text(encoding="utf-8")
        self.assertIn(PROFILE_INPUT, workflow)
        self.assertEqual(workflow.count(RELEASE), 1)
        self.assertEqual(workflow.count(SEED_RUNS), 2)
        gate = re.search(r"(?m)^    if: (.+)$", workflow.split("\n  deep:\n")[1]).group(1)
        self.assertIn(f"{TAG} || github.event_name != 'push' || ", gate)


if __name__ == "__main__":
    unittest.main()
