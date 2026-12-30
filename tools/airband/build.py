#!/usr/bin/env python3
"""Makes windows/assets/airband/ourairports.txt.gz, the world list of airfield frequencies.

    python3 tools/airband/build.py            downloads the two tables from OurAirports
    python3 tools/airband/build.py <folder>   uses airports.csv and airport-frequencies.csv there

OurAirports (https://ourairports.com/data/) is in the public domain. lvnl.csv, milaip.csv and skeyes.csv beside
the result are kept by hand from the national guides: see the head of each file.

Lines of the result: "@ source date", then per airfield
    A|code|name|lat|lon|m            m = military, else empty
    F|service|call sign|channel MHz  one per channel of that airfield
"""
import csv, datetime, gzip, io, pathlib, re, sys, urllib.request

URL = "https://raw.githubusercontent.com/davidmegginson/ourairports-data/main/"
OUT = pathlib.Path(__file__).resolve().parents[2] / "windows/assets/airband/ourairports.txt.gz"

# OurAirports' types, and words in the description, by the service they stand for
SERVICES = [
    ("Ground", r"GND|GRD|CLD|DEL|CLNC|TAXI|GROUND|DELIVERY|CLEARANCE|APRON|RAMP"),
    ("Tower", r"TWR|TOWER|TML|VFR ADV"),
    ("Approach", r"APP|DEP|ARR|A/D|RDR|DIR|TMA|RAPCON|APPROACH|DEPARTURE|ARRIVAL|TRACON"),
    ("Radar", r"CNTR|ACC|CTR|CENTER|CENTRE|CONTROL|RADAR|ARTCC"),
    ("Atis", r"ATIS|AWOS|ASOS|AWIS|AWIB|VOLMET|D-ATIS|WX"),
    ("Info", r"FIS|FSS|RCO|FCC"),
    ("Field", r"CTAF|UNIC|UNICOM|AFIS|RDO|RADIO|INFO|A/G|ATF|MF|TRAFFIC|MULTICOM|ARCAL|SAFETYCOM|AFTN"),
]
MILITARY = re.compile(
    r"\b(air ?base|air force|afb|naval|nas|army|raf|rnas|military|fliegerhorst|heliport army|mcas|"
    r"joint base|angb|arb|base aérienne|ba \d+)\b", re.I)


def service(kind, text):
    """The type column decides; only when it says nothing known, the description does."""
    for s in (kind, text):
        for name, words in SERVICES:
            if re.search(rf"(?<![A-Z])(?:{words})(?![A-Z])", s.upper()):
                return name
    return "Other"


def table(name):
    if len(sys.argv) > 1:
        return (pathlib.Path(sys.argv[1]) / name).read_text("utf-8")
    with urllib.request.urlopen(URL + name) as r:
        return r.read().decode("utf-8")


def clean(s):
    return re.sub(r"[\s|]+", " ", s).strip()


airports = {r["ident"]: r for r in csv.DictReader(io.StringIO(table("airports.csv")))}
by_place = {}
for f in csv.DictReader(io.StringIO(table("airport-frequencies.csv"))):
    a = airports.get(f["airport_ident"])
    try:
        mhz = float(f["frequency_mhz"])
    except ValueError:
        continue
    if not a or a["type"] == "closed" or not (118 <= mhz < 137 or 225 <= mhz < 400):
        continue
    text = clean(f["description"]) or clean(f["type"])
    # a two-decimal value such as 119.48 is a channel name without its last digit; padding it with a
    # zero gives the same carrier either way (see `carrier` in windows/src/airband.rs)
    by_place.setdefault(a["ident"], set()).add((service(f["type"], text), text, f"{mhz:.3f}"))

out = [f"@ OurAirports {datetime.date.today()}"]
for ident, rows in sorted(by_place.items()):
    a = airports[ident]
    # ET.. = German military airfields; on UHF nearly everything is military
    mil = MILITARY.search(a["name"]) or re.fullmatch(r"ET[A-Z]{2}", ident)
    code = a["icao_code"] or ident
    out.append("A|{}|{}|{:.4f}|{:.4f}|{}".format(
        code, clean(a["name"]), float(a["latitude_deg"]), float(a["longitude_deg"]), "m" if mil else ""))
    out += ["F|" + "|".join(r) for r in sorted(rows)]
data = ("\n".join(out) + "\n").encode()
OUT.write_bytes(gzip.compress(data, 9, mtime=0))
print(f"{len(by_place)} airfields, {sum(map(len, by_place.values()))} channels, "
      f"{len(data)} bytes, {OUT.stat().st_size} compressed")
