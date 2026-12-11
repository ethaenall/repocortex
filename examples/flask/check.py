"""Run inside a disposable Flask checkout with the evaluation dependencies."""
from pathlib import Path
import os
import shutil
import subprocess
import sys

tests = ["tests/test_basic.py", "tests/test_templating.py"]
if sys.argv[1:] in (["--probe"], ["--pair"]):
    target = Path("tests/test_plain_template.py")
    shutil.copyfile(Path(__file__).with_name(target.name), target)
    tests.append(str(target))

if sys.argv[1:] == ["--pair"]:
    tests = ["tests/test_basic.py::test_session_accessed",
             "tests/test_plain_template.py::test_plain_template"]

os.environ["PYTHONPATH"] = str(Path("src").resolve())
os.environ["PYTHONHASHSEED"] = "0"
sys.exit(subprocess.call([sys.executable, "-m", "pytest", "-q", "--tb=short",
                          "-o", "junit_family=xunit1",
                          "--junitxml", os.environ["REPOCORTEX_JUNIT"], *tests]))
