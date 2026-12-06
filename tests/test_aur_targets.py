import contextlib
import io
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import app

app.PANEL_FILE = Path("/dev/null")  # Never the user's saved panel state.


def package(name, kind="aur"):
    return {"id": name, "name": name, "kind": kind, "source": "aur" if kind == "aur" else "extra", "version": "1"}


class AurTargetTests(unittest.TestCase):
    """Each AUR package runs in its own helper call, so one that Traur stops is not silently
    the end of unrelated ones, and nothing is ever reported as built when it was not."""

    def setUp(self):
        self.output = io.StringIO()
        self.enterContext(contextlib.redirect_stdout(self.output))
        self.directory = self.enterContext(tempfile.TemporaryDirectory())
        for key, value in (("AUR_HELPER", "paru"), ("HELPER_STYLE", "pacman"), ("TRAUR_ENABLED", False),
                           ("traur_available", lambda: True), ("paru_scans_before_build", lambda: True),
                           ("confirm_build", lambda name, tier: False),
                           ("CONFIG_FILE", Path(self.directory) / "config.json")):
            self.enterContext(patch.object(app, key, value))

    def test_a_stopped_package_asks_before_the_remaining_ones_and_is_reported(self):
        for answer, built in ((True, ["extra/repo", "bad", "good"]), (False, ["extra/repo", "bad"])):
            calls = []
            with self.subTest(answer=answer), patch.object(app.subprocess, "call", side_effect=lambda command: calls.append(command[-1]) or (1 if command[-1] == "bad" else 0)), patch.object(app, "confirm", return_value=answer) as confirm, self.assertRaises(app.Error) as stopped:
                app.perform("install", [package("repo", "repo"), package("bad"), package("good")])
            self.assertEqual(calls, built)
            confirm.assert_called_once_with("Continue with the remaining 1 AUR package(s)?")
            self.assertEqual(str(stopped.exception), "Not installed: bad" if answer else "Not installed: bad, good")
            self.assertIn("STOP: AUR package bad was not installed (exit 1).", self.output.getvalue())

    def test_a_single_or_last_package_stops_without_a_question(self):
        with patch.object(app.subprocess, "call", return_value=1), patch.object(app, "confirm", side_effect=AssertionError("nothing left to ask about")), self.assertRaisesRegex(app.Error, "Not installed: last"):
            app.perform("install", [package("last")])

    def test_an_interrupt_stops_every_remaining_package_without_a_question(self):
        for code in (130, 143, -2):
            with self.subTest(code=code), patch.object(app.subprocess, "call", return_value=code) as transaction, patch.object(app, "confirm", side_effect=AssertionError("must not ask")), self.assertRaises(KeyboardInterrupt):
                app.perform("install", [package("first"), package("second")])
            transaction.assert_called_once()

    def test_system_repositories_update_before_aur_packages_one_by_one(self):
        events = []
        with patch.object(app, "aur_update_names", return_value=["bad", "good"]), patch.object(app.subprocess, "call", side_effect=lambda command: events.append(command) or (1 if command[-1] == "bad" else 0)), patch.object(app, "confirm", return_value=True), self.assertRaisesRegex(app.Error, "Not updated: bad"):
            app.update_system()
        self.assertEqual(events[0], ["paru", "-Syu", "--repo"])
        self.assertEqual([command[-1] for command in events[1:]], ["bad", "good"])
        self.assertNotIn("--needed", events[1])  # VCS packages rebuild with an unchanged version.

    def test_dependencies_already_updated_are_not_reinstalled(self):
        with patch.object(app, "aur_update_names", side_effect=[["first", "dependency"], []]), patch.object(app.subprocess, "call", return_value=0) as transaction:
            app.update_system()
        self.assertEqual([item.args[0] for item in transaction.call_args_list],
                         [["paru", "-Syu", "--repo"], ["paru", "-S", "--aur", "--", "first"]])

    def test_system_update_reports_each_aur_target_and_progress(self):
        with patch.object(app, "aur_update_names", side_effect=[["first", "second"], ["second"]]), patch.object(app, "run_aur_target") as update, patch.object(app.subprocess, "call", return_value=0):
            app.update_system()
        self.assertEqual([call.args for call in update.call_args_list], [("first", True), ("second", True)])
        for line in ("Updating repository packages...", "Found 2 AUR update(s).", "Updating AUR package 1/2: first",
                     "Finished AUR package: second"):
            self.assertIn(line, self.output.getvalue())

    def test_aur_update_failure_identifies_the_package(self):
        with patch.object(app, "aur_update_names", return_value=["broken"]), patch.object(app.subprocess, "call", side_effect=[0, 7]) as transaction, self.assertRaisesRegex(app.Error, "Not updated: broken"):
            app.update_system()
        self.assertEqual(transaction.call_count, 2)
        self.assertIn("AUR package broken was not updated (exit 7).", self.output.getvalue())

    def test_a_report_that_is_not_confirmed_stops_only_that_package(self):
        app.configure_helper("aura")
        app.TRAUR_ENABLED = True

        def audit(records, strict=False):
            if records[0]["name"] == "bad":
                raise app.Error("Traur: Suspicious. Not confirmed.")

        with patch.object(app, "audit", side_effect=audit), patch.object(app, "confirm", return_value=True), patch.object(app.subprocess, "call", return_value=0) as transaction, self.assertRaisesRegex(app.Error, "Not installed: bad"):
            app.perform("install", [package("bad"), package("good")])
        self.assertEqual([item.args[0] for item in transaction.call_args_list], [["aura", "-A", "--", "good"]])

    def test_the_main_menu_has_no_override_list(self):
        self.assertNotIn("skipped", [record["id"] for record in app.main_records()])
        self.assertFalse(hasattr(app, "LAST_SKIPPED"))


if __name__ == "__main__":
    unittest.main()
