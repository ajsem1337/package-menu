"""package-menu against the real Traur on PATH (needs network access to the AUR)."""

import contextlib
import io
import json
from pathlib import Path
import shutil
import subprocess
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import app

app.PANEL_FILE = Path("/dev/null")  # Never the user's saved panel state.

PACKAGE = "paru"  # Long-lived AUR package; its verdict is read from Traur, never assumed.


def record(name):
    return {"name": name, "source": "aur", "kind": "aur", "version": ""}


@unittest.skipUnless(shutil.which("traur"), "install traur (official release) for the real-scanner tests")
class RealTraurTests(unittest.TestCase):
    def setUp(self):
        # Aura has no pre-build hook: package-menu shows Traur's report on the AUR package first.
        for key, value in (("AUR_HELPER", "aura"), ("HELPER_STYLE", "aura"), ("TRAUR_ENABLED", True),
                           ("paru_scans_before_build", lambda: True)):
            self.enterContext(patch.object(app, key, value))
        self.asked = []
        self.enterContext(patch.object(app, "confirm_build", side_effect=lambda name, tier: self.asked.append(tier) or False))
        self.scans = []
        real_capture = app.capture

        def counted(argv, *args, **kwargs):
            if argv[0] == "traur":
                self.scans.append(argv)
            return real_capture(argv, *args, **kwargs)
        self.enterContext(patch.object(app, "capture", side_effect=counted))

    def verdict(self, name):
        completed = subprocess.run(["traur", "scan", name, "--json"], capture_output=True, text=True, timeout=90)
        try:
            return json.loads(completed.stdout), completed.returncode
        except ValueError:
            self.skipTest("the AUR is unreachable: " + completed.stderr.strip()[:120])

    def test_report_first_follows_traurs_verdict_with_one_scan(self):
        report, code = self.verdict(PACKAGE)
        self.assertEqual(report["schema_version"], 2)
        passes = code == 0 and report["tier"] in ("Trusted", "Ok") and report["override_gate_fired"] is None
        with patch.object(app.subprocess, "call", return_value=0) as helper, contextlib.redirect_stdout(io.StringIO()) as output:
            if passes:
                app.run_aur_target(PACKAGE)
            else:
                with self.assertRaises(app.Error):
                    app.run_aur_target(PACKAGE)
        self.assertEqual(helper.called, passes)
        self.assertEqual(self.scans, [["traur", "scan", PACKAGE, "--json"]])
        self.assertEqual(bool(self.asked), not passes and report["tier"] != "Malicious")
        self.assertIn("Result: " + report["tier"], output.getvalue())
        self.assertIn(f"Trust score: {report['score']} / 100", output.getvalue())

    def test_scanner_failure_is_not_a_pass(self):
        name = "package-menu-test-no-such-package"
        with patch.object(app.subprocess, "call", return_value=0) as helper, contextlib.redirect_stdout(io.StringIO()) as output, self.assertRaises(app.Error):
            app.run_aur_target(name)
        helper.assert_not_called()
        self.assertIn("NO VALID AUDIT RESULT", output.getvalue())
        self.assertEqual(self.asked, [None])  # Traur's inconclusive question, default no.

    def test_disabled_integration_runs_the_helper_without_any_scan(self):
        app.TRAUR_ENABLED = False
        with patch.object(app.subprocess, "call", return_value=0) as helper, contextlib.redirect_stdout(io.StringIO()):
            app.run_aur_target(PACKAGE)
        self.assertEqual(self.scans, [])
        self.assertEqual(helper.call_args.args[0], ["aura", "-A", "--", PACKAGE])

    def test_paru_and_yay_leave_the_scan_to_traur_prebuild(self):
        for helper_name, prefix in (("paru", ["paru", "-S"]), ("yay", ["yay", "--makepkg", str(app.BUNDLED_WRAPPER)])):
            app.configure_helper(helper_name)
            with self.subTest(helper=helper_name), patch.object(app.subprocess, "call", return_value=0) as helper, contextlib.redirect_stdout(io.StringIO()):
                app.run_aur_target(PACKAGE)
            self.assertEqual(self.scans, [])  # No duplicate package-menu scan.
            self.assertEqual(helper.call_args.args[0][:len(prefix)], prefix)


if __name__ == "__main__":
    unittest.main()
