"""Regression checks for the portable launcher's local settings overlay."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest

sync = runpy.run_path(str(Path(__file__).with_name("start.py")))["sync"]


class ProfileTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.source = Path(temp.name) / "PDE Winc"
        self.target = Path(temp.name) / "demo"
        self.source.mkdir()
        self.target.mkdir()
        self.shared = self.source / "config.json"
        self.local = self.target / "config.json"

    def test_shortcuts_follow_pde_per_action_except_local_edits(self):
        self.shared.write_text(
            '\ufeff{ // preset\n "keyboard":{"keymap":"vscode","shortcuts":'
            '{"save":["alt+f alt+s"],"quit":[],"find":["ctrl+f"],"previousTab":[]}},'
            '"ui":{"font":"A /* B */ // C"},}', encoding="utf-8")
        self.local.write_text("{}", encoding="utf-8")
        sync(self.source, self.target)
        local = json.loads(self.local.read_text(encoding="utf-8"))
        self.assertEqual(local["ui"]["font"], "A /* B */ // C")
        changes = local["keyboard"]["shortcuts"]
        self.assertEqual(changes["quit"], [])
        changes["save"] = ["ctrl+s"]
        del changes["previousTab"]
        self.local.write_text(json.dumps(local), encoding="utf-8")
        self.shared.write_text(json.dumps({"keyboard":{"keymap":"vscode","shortcuts":{
            "save":["alt+s"],"find":["alt+f"],"quickNote":["ctrl+alt+j"],"previousTab":["alt+p"]
        }}}), encoding="utf-8")
        sync(self.source, self.target)
        updated = self.local.read_bytes()
        self.assertEqual(json.loads(updated)["keyboard"]["shortcuts"], {
            "save":["ctrl+s"], "find":["alt+f"], "quickNote":["ctrl+alt+j"]})
        sync(self.source, self.target)
        self.assertEqual(self.local.read_bytes(), updated)

    def test_permissions_and_history_do_not_transfer(self):
        self.shared.write_text('{"git":{"trustAllRepositories":true,"enabled":true}}')
        prefs = "agent-preferences.json"
        (self.source/prefs).write_text(
            '{"a":{"model":"fixture","effort":"high","fullAccess":true,"mode":"unsafe"}}')
        (self.source/"state.json").write_text('{"private":true}')
        (self.source/"agent-history").mkdir()
        original = {p:p.read_bytes() for p in self.source.iterdir() if p.is_file()}
        sync(self.source, self.target)
        self.assertEqual(json.loads(self.local.read_bytes()), {"git":{"enabled":True}})
        self.assertEqual(json.loads((self.target/prefs).read_bytes()),
                         {"a":{"model":"fixture","effort":"high"}})
        self.assertFalse((self.target/"state.json").exists())
        self.assertFalse((self.target/"agent-history").exists())
        self.assertTrue(all(p.read_bytes()==data for p,data in original.items()))

    def test_invalid_profile_is_not_overwritten(self):
        self.shared.write_text('{"keyboard":{}}')
        self.local.write_text('{"keyboard":')
        with self.assertRaises(ValueError):
            sync(self.source,self.target)
        self.assertEqual(self.local.read_text(), '{"keyboard":')
        with self.assertRaises(ValueError):
            sync(self.source,self.source)


if __name__ == "__main__":
    unittest.main()
