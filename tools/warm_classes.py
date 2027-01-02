"""Write the list of library classes that the desktop app loads ahead (WarmClasses.kt).

    1. Walk through all screens with JAVA_TOOL_OPTIONS=-Xlog:class+load=info:file=classes-%p.log (tools/desktop_tour.py).
    2. python tools/warm_classes.py classes-*.log

Needed again after an update of Compose, Ktor or Java: names that are gone are skipped, new ones are not loaded ahead.
"""
import re, sys
from pathlib import Path

# Our own classes are listed by the app itself; the rest belongs to the test run or is made by Java on the fly.
OTHERS = re.compile(r"ai\.vetro\.|org\.(gradle|junit|slf4j|opentest4j|apiguardian|hamcrest)\.|com\.esotericsoftware|worker\.|kotlin\.test|net\.rubygrapefruit|jdk\.proxy|com\.sun\.proxy|java\.lang\.invoke\.(LambdaForm|BoundMethodHandle)\$|jdk\.internal\.(reflect\.Generated|event)|sun\.(launcher|instrument)")
names = {}
for log in sys.argv[1:]:
    text = Path(log).read_text("utf8", "ignore")
    if "ai.vetro.MainKt " not in text: continue  # Gradle's own process
    for name in re.findall(r"\] (\S+) source: ", text):
        if "/" not in name and "$$Lambda" not in name and not OTHERS.match(name): names[name] = None
out = Path(__file__).resolve().parent.parent / "app-kmp/composeApp/src/desktopMain/resources/warm-classes.txt"
out.write_text("\n".join(names) + "\n", "utf8", newline="\n")
print(len(names), "classes,", out.stat().st_size // 1024, "KB")
