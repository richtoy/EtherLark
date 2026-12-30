#!/usr/bin/env python3
"""Collects the licence notices of everything this fork builds into its two apps.

Run it from the repository after changing a dependency, then commit the two files it writes:

* windows/THIRD-PARTY-LICENSES.txt  shown in the Windows app (gear menu > About > Third-party licences)
* docs/legal/third-party.md         a page of the manual, which is also the Android app's offline help

The Rust crates come from `cargo metadata`, limited to what is linked for each target (no build
tools or test dependencies). C and C++ sources in this repository are listed in COMPONENTS below.
Only the Android libraries that this fork adds are covered here: the ones of the original app are
in docs/about.md and in the app's About screen.
"""
import json
import os
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DAB = "nativedab/src/main/cpp/"
NATIVE = "windows/native/"
FAAD2_NOTICE = "Code from FAAD2 is copyright (c) Nero AG, www.nero.com"

GPL2 = "GNU General Public License, version 2 or later (GPL version 3 below also applies)"

# name, where the notice comes from: (file, first line, last line) or plain text, apps
COMPONENTS = [
    ("RF Analyzer", "Copyright (C) 2014-2026 Dennis Mantz\nhttps://github.com/demantz/RFAnalyzer\n" + GPL2, "WA"),
    ("dab-cmdline (DAB/DAB+ decoder)",
     "Copyright (C) 2013-2025 Jan van Katwijk, Lazy Chair Computing\n"
     "With contributions by Stefan Pöschel and others (see nativedab/src/main/cpp/dab/AUTHORS)\n"
     "https://github.com/JvanKatwijk/dab-cmdline\n" + GPL2 +
     "\nModified in this fork: KISS FFT instead of FFTW, reception and memory fixes.", "WA"),
    ("FAAD2 (AAC decoder)",
     FAAD2_NOTICE + "\nCopyright (C) 2003-2005 M. Bakker, Nero AG, http://www.nero.com\n" + GPL2, "WA"),
    ("GNU Radio (fire code checker in dab-cmdline)",
     "Copyright 2004, 2010 Free Software Foundation, Inc.\n"
     "GNU General Public License, version 3 or later", "WA"),
    ("Reed-Solomon decoder in dab-cmdline",
     "Copyright 2002 Phil Karn, KA9Q\nCopyright 2015 Jan van Katwijk\nGNU General Public License", "WA"),
    ("Spiral Viterbi decoder in dab-cmdline", (DAB + "dab/src/support/viterbi-spiral/spiral-no-sse.c", "This code was", "SUCH DAMAGE"), "WA"),
    ("mm_malloc.h in dab-cmdline", (DAB + "dab/includes/backend/mm_malloc.h", "Copyright .c. 2005", "SUCH DAMAGE"), "WA"),
    ("kjmp2 (MPEG audio layer II decoder in dab-cmdline)", (DAB + "dab/src/backend/audio/mp2processor.cpp", "Copyright .C. 2006", r"^\s+distribution\."), "WA"),
    ("PABLIO ring buffer in dab-cmdline", (DAB + "dab/ringbuffer.h", "Author: Phil Burk", "OTHER DEALINGS"), "WA"),
    ("KISS FFT", (DAB + "kissfft/kiss_fft.c", "Copyright", "All rights reserved"), "WA"),
    ("librtlsdr",
     "Copyright (C) 2012-2014 Steve Markgraf, Dimitri Stolnikov and contributors (osmocom rtl-sdr)\n"
     "Tuner drivers: Harald Welte, Sylvain Munaut, Hoernchen, Hans-Frieder Vogt, Mauro Carvalho Chehab and others\n" + GPL2, "W"),
    ("libhackrf", ("libhackrf/src/main/cpp/libhackrf/hackrf.c", "Copyright", "SUCH DAMAGE"), "W"),
    ("libusb",
     "Copyright (C) the libusb contributors, https://libusb.info\n"
     "GNU Lesser General Public License, version 2.1 or later (full text below)", "W"),
    ("gqrx / CuteSDR (GQRX waterfall colours)", ("docs/about.md", "Copyright 2010 Moe", "or implied, of Moe"), "W"),
    ("dump1090-mutability (list of aircraft address blocks per country)",
     "Copyright (C) 2014, 2015 Oliver Jowett and others\n"
     "https://github.com/mutability/dump1090\n" + GPL2, "W"),
    ("Air station lists (windows/assets/airband)",
     "ourairports.txt.gz: OurAirports, https://ourairports.com/data/, public domain\n"
     "lvnl.csv: Luchtverkeersleiding Nederland (LVNL), AIP Netherlands, https://eaip.lvnl.nl, not copyright\n"
     "protected; LVNL is named as the source and does not endorse this program\n"
     "milaip.csv: Netherlands Ministry of Defence, MilAIP Netherlands, https://www.ministryofdefence.nl\n"
     "Creative Commons Attribution-ShareAlike 4.0, https://creativecommons.org/licenses/by-sa/4.0/\n"
     "Rearranged and shortened. That file stays under this licence.\n"
     "skeyes.csv: names and frequencies of three sectors, facts from the AIP Belgium and Luxembourg published\n"
     "by skeyes, https://ops.skeyes.be, which does not endorse this program", "W"),
    ("MinGW-w64 runtime and winpthreads",
     "The MinGW-w64 runtime is in the public domain or under permissive licences.\n"
     "winpthreads: Copyright (c) 2011-2016 mingw-w64 project, MIT License (text as for the crates below);\n"
     "parts Copyright (c) 2010 Lockless Inc. and 1992, 1993 The Regents of the University of California,\n"
     "BSD 3-clause license (text as for KISS FFT above)\n"
     "libgcc and libstdc++: GPL version 3 with the GCC Runtime Library Exception", "W"),
    ("Rust standard library", "Copyright (c) The Rust Project Contributors\nMIT License or Apache License 2.0 (texts below)", "WA"),
]

BSD3 = """Redistribution and use in source and binary forms, with or without modification, are permitted
provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this list of conditions
   and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions
   and the following disclaimer in the documentation and/or other materials provided with the
   distribution.
3. Neither the name of the copyright holder nor the names of its contributors may be used to endorse
   or promote products derived from this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR
IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND
FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR
CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER
IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF
THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE."""


def tidy(text):
    text = text.replace("\r\n", "\n").replace("\f", "").replace("\t", "    ")
    return "\n".join(l.rstrip() for l in text.strip("\n").split("\n"))


def excerpt(path, first, last):
    """The lines of a source file's notice, without its comment characters."""
    out, commented = [], False
    for line in (ROOT / path).read_text(encoding="utf-8", errors="replace").splitlines():
        if not out:
            if not re.search(first, line):
                continue
            commented = bool(re.match(r"\s*\*", line))
        if commented:
            line = re.sub(r"^\s*\*\*? ?|\s*\*\*\s*$", "", line)
        out.append(line)
        if re.search(last, line):
            return tidy("\n".join(out))
    raise SystemExit(f"{path}: licence notice not found, update COMPONENTS")


def crates(manifest, target):
    """The crates linked into the build for `target`: name, version, licence, authors, folder."""
    meta = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target,
         "--manifest-path", str(ROOT / manifest)]))
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    packages = {p["id"]: p for p in meta["packages"]}
    seen, todo = set(), [meta["resolve"]["root"]]
    while todo:
        i = todo.pop()
        if i in seen:
            continue
        seen.add(i)
        todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    return sorted((p for p in (packages[i] for i in seen) if p["source"]),
                  key=lambda p: (p["name"], p["version"]))


def licence_files(crate):
    """A crate's licence texts. Of a free choice that includes MIT, only the MIT text is needed."""
    folder = Path(crate["manifest_path"]).parent
    found = []
    for base, dirs, files in os.walk(folder):
        dirs[:] = [d for d in dirs if d not in ("src", "tests", "examples", "benches", ".git", "libusb")]
        found += [Path(base) / f for f in files
                  if re.search(r"licen[cs]e|copying|copyright|notice|(^|-)(OFL|UFL|Hack-Regular|egui-icons)\.txt$", f, re.I)
                  and not re.search(r"\.(rs|html|toml|py|sh|ttf)$", f)]
    expr = crate["license"] or ""
    if " AND " not in expr and re.search(r"\bMIT\b", expr) and ("OR" in expr or "/" in expr):
        mit = [f for f in found if re.search(r"mit", f.name, re.I)]
        found = mit or found
    return sorted(found)


def crate_section(list_of_crates):
    """[(heading, text)]: identical texts are printed once, with all the crates they belong to."""
    texts, apache, bsl = {}, None, None
    for c in list_of_crates:
        for f in licence_files(c):
            t = tidy(f.read_text(encoding="utf-8", errors="replace"))
            if "Apache License" in t[:200] and "END OF TERMS" in t:
                apache = apache or t
            if t.startswith("Boost Software License"):
                bsl = t
    mit = next(tidy(f.read_text(encoding="utf-8")) for c in list_of_crates for f in licence_files(c)
               if "Permission is hereby granted" in f.read_text(encoding="utf-8", errors="replace"))
    mit_terms = mit[mit.index("Permission is hereby granted"):]
    for c in list_of_crates:
        label = f'{c["name"]} {c["version"]}'
        found = [tidy(f.read_text(encoding="utf-8", errors="replace")) for f in licence_files(c)]
        who = "Copyright (c) " + (", ".join(re.sub(r"\s*<.*?>", "", a) for a in c["authors"]) or f'the {c["name"]} authors')
        has_own_terms = any(re.search(r"Permission is hereby|Apache License|Boost Software|Mozilla Public|warranty|WARRANT", t) for t in found)
        if not has_own_terms or c["name"] == "epaint_default_fonts":
            # The published crate has no licence file: the standard text of the licence it names
            if re.search(r"\bMIT\b", c["license"]):
                found.append(f"MIT License\n\n{who}\n\n{mit_terms}")
            elif "Apache-2.0" in c["license"] and apache:
                found.append(f"{who}\n\nLicensed under the Apache License, Version 2.0 (full text in this list).")
                texts.setdefault(apache, [])
            elif c["license"] == "BSL-1.0" and bsl:
                found.append(f"{who}\n\n{bsl}")
            else:
                raise SystemExit(f"{label}: no licence text for {c['license']}")
        for t in found:
            if "Apache License" in t[:200] and "END OF TERMS" in t:
                t = apache  # copies differ only in layout and in the unused example at the end
            texts.setdefault(t, []).append(label)
    return [(", ".join(names) or "Apache License 2.0", t) for t, names in texts.items()]


def build(app, manifest, target):
    parts = []
    for name, notice, apps in COMPONENTS:
        if app not in apps:
            continue
        text = tidy(notice if isinstance(notice, str) else excerpt(*notice))
        if name == "KISS FFT":
            text += "\nhttps://github.com/mborgerding/kissfft\n\n" + BSD3
        parts.append((name, text))
    listed = crates(manifest, target)
    rust = crate_section(listed)
    if app == "W":
        usb = next(c for c in listed if c["name"] == "libusb1-sys")
        lgpl = Path(usb["manifest_path"]).parent / "libusb/COPYING"
        full = [("GNU Lesser General Public License, version 2.1 (libusb)", tidy(lgpl.read_text()))]
    else:
        full = []
    full.append(("GNU General Public License, version 3", tidy((ROOT / "LICENSES/GPL-3.0.txt").read_text())))
    return listed, parts, rust, full


def windows_text():
    listed, parts, rust, full = build("W", "windows/Cargo.toml", "x86_64-pc-windows-gnu")
    out = ["ETHERLARK FOR WINDOWS: THIRD-PARTY LICENCES", "",
           "This program as a whole is distributed under the GNU General Public License, version 3 or later",
           "(full text at the end). Source code: https://github.com/richtoy/Etherlark",
           "The source of the Rust libraries, unmodified, is at https://crates.io.", "",
           "Generated by tools/licenses/third_party.py: do not edit.", ""]
    for title, group in (("", parts), ("RUST LIBRARIES", rust), ("FULL LICENCE TEXTS", full)):
        if title:
            out += ["#" * 90, title, "#" * 90, ""]
        if title == "RUST LIBRARIES":
            out += [f'{c["name"]} {c["version"]}: {c["license"]}' for c in listed] + [""]
        for name, text in group:
            out += ["=" * 90, name, "=" * 90, "", text, ""]
    (ROOT / "windows/THIRD-PARTY-LICENSES.txt").write_text("\n".join(out).rstrip() + "\n", encoding="utf-8")
    print("Windows:", len(listed), "crates,", len("\n".join(out)) // 1024, "KB")


def manual_page():
    listed, parts, rust, full = build("A", "nativewireless/rust/Cargo.toml", "aarch64-linux-android")
    out = ["# Third-Party Licences of This Fork", "",
           "The parts below were added to the Android app by this fork. The app as a whole is distributed under",
           "the GNU General Public License, version 3 or later (full text at the end). The licences of the",
           "libraries that the original RF Analyzer uses are on the [About](../about.md) page.", "",
           "Source code of this version: [github.com/richtoy/Etherlark](https://github.com/richtoy/Etherlark).", "",
           "<!-- Generated by tools/licenses/third_party.py: do not edit -->", "", "## DAB+ Decoder and General", ""]
    def block(name, text):
        return [f"### {name}", "", "```text", text, "```", ""]
    for p in parts:
        out += block(*p)
    out += ["## Rust Libraries (Wi-Fi and Bluetooth Decoders)", "", "| Library | Licence |", "|---|---|"]
    out += [f'| {c["name"]} {c["version"]} | {c["license"]} |' for c in listed] + [""]
    for p in rust:
        out += block(*p)
    out += ["## Full Licence Text", ""]
    for p in full:
        out += block(*p)
    (ROOT / "docs/legal/third-party.md").write_text("\n".join(out).rstrip() + "\n", encoding="utf-8")
    print("Android:", len(listed), "crates,", len("\n".join(out)) // 1024, "KB")


if __name__ == "__main__":
    windows_text()
    manual_page()
